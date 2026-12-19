use std::sync::{Arc, atomic::AtomicBool};

use discord_rich_presence::{
    DiscordIpc, DiscordIpcClient,
    activity::{Activity, Assets, Button},
};
use sqlx::SqlitePool;
use tokio::sync::{Mutex, RwLock};

use crate::State;
use crate::state::LocalServerState;
use crate::state::instances::adapters::sqlite::instance_rows;

/// Saikinth's own Discord application.
const DISCORD_APPLICATION_ID: &str = "1583426558075338794";
/// The application has no uploaded art assets; Discord also accepts an image
/// URL as the asset key.
const LARGE_IMAGE: &str =
    "https://raw.githubusercontent.com/GSaiki26/saikinth/main/logo.png";
const LARGE_TEXT: &str = "Saikinth";
const DOWNLOAD_LABEL: &str = "Download Saikinth";
const DOWNLOAD_URL: &str =
    "https://github.com/GSaiki26/saikinth/releases/latest";
/// Discord rejects the whole activity when `details` or `state` is longer
/// than 128 characters. Lines are kept within 128 bytes, which is never
/// fewer characters, so they always fit.
const MAX_LINE_BYTES: usize = 128;
const ELLIPSIS: char = '…';

pub struct DiscordGuard {
    client: Arc<RwLock<DiscordIpcClient>>,
    connected: Arc<AtomicBool>,
    /// Serializes [`DiscordGuard::clear_to_default`], so the activity set
    /// last is derived from the latest state.
    refresh: Mutex<()>,
}

impl DiscordGuard {
    /// Initialize discord IPC client, and attempt to connect to it
    /// If it fails, it will still return a DiscordGuard, but the client will be unconnected
    pub fn init() -> crate::Result<DiscordGuard> {
        let dipc = DiscordIpcClient::new(DISCORD_APPLICATION_ID);

        Ok(DiscordGuard {
            client: Arc::new(RwLock::new(dipc)),
            connected: Arc::new(AtomicBool::new(false)),
            refresh: Mutex::new(()),
        })
    }

    /// If the client failed connecting during init(), this will check for connection and attempt to reconnect
    /// This MUST be called first in any client method that requires a connection, because those can PANIC if the client is not connected
    /// (No connection is different than a failed connection, the latter will not panic and can be retried)
    pub async fn retry_if_not_ready(&self) -> bool {
        let mut client = self.client.write().await;
        if !self.connected.load(std::sync::atomic::Ordering::Relaxed) {
            if client.connect().is_ok() {
                self.connected
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                return true;
            }
            return false;
        }
        true
    }

    /// Set the activity to the given message
    /// First checks if discord is disabled, and if so, clear the activity instead
    pub async fn set_activity(
        &self,
        msg: &str,
        reconnect_if_fail: bool,
        pool: &SqlitePool,
    ) -> crate::Result<()> {
        // Check if discord is disabled, and if so, clear the activity instead
        let settings = crate::state::Settings::get(pool).await?;
        if !settings.discord_rpc {
            Ok(self.clear_activity(true).await?)
        } else {
            Ok(self.force_set_activity(msg, reconnect_if_fail).await?)
        }
    }

    /// Sets the activity to the given message, regardless of if discord is disabled or offline
    /// Should not be used except for in the above method, or if it is already known that discord is enabled (specifically for state initialization) and we are connected to the internet
    pub async fn force_set_activity(
        &self,
        msg: &str,
        reconnect_if_fail: bool,
    ) -> crate::Result<()> {
        self.push_activity(None, msg, reconnect_if_fail).await
    }

    /// Sends `details` above `state` with the Saikinth logo and download
    /// button, without checking whether Discord is enabled.
    async fn push_activity(
        &self,
        details: Option<&str>,
        state: &str,
        reconnect_if_fail: bool,
    ) -> crate::Result<()> {
        // Attempt to connect if not connected. Do not continue if it fails, as the client.set_activity can panic if it never was connected
        if !self.retry_if_not_ready().await {
            return Ok(());
        }

        let mut activity = Activity::new()
            .state(state)
            .assets(
                Assets::new()
                    .large_image(LARGE_IMAGE)
                    .large_text(LARGE_TEXT),
            )
            .buttons(vec![Button::new(DOWNLOAD_LABEL, DOWNLOAD_URL)]);
        if let Some(details) = details {
            activity = activity.details(details);
        }

        // Attempt to set the activity
        // If the existing connection fails, attempt to reconnect and try again
        let mut client: tokio::sync::RwLockWriteGuard<'_, DiscordIpcClient> =
            self.client.write().await;
        let res = client.set_activity(activity.clone());

        if reconnect_if_fail {
            if let Err(_e) = res {
                client.reconnect()?;
                return Ok(client.set_activity(activity)?); // try again, but don't reconnect if it fails again
            }
        } else {
            res?;
        }

        Ok(())
    }

    /// Clear the activity entirely ('disabling' the RPC until the next set_activity)
    pub async fn clear_activity(
        &self,
        reconnect_if_fail: bool,
    ) -> crate::Result<()> {
        // Attempt to connect if not connected. Do not continue if it fails, as the client.clear_activity can panic if it never was connected
        if !self.retry_if_not_ready().await {
            return Ok(());
        }

        // Attempt to clear the activity
        // If the existing connection fails, attempt to reconnect and try again
        let mut client = self.client.write().await;
        let res = client.clear_activity();

        if reconnect_if_fail {
            if res.is_err() {
                client.reconnect()?;
                return Ok(client.clear_activity()?); // try again, but don't reconnect if it fails again
            }
        } else {
            res?;
        }
        Ok(())
    }

    /// Sets the activity derived from the current state: hosting a running
    /// local server, else playing a running instance, else idling. Clears it
    /// when Discord presence is disabled.
    pub async fn clear_to_default(
        &self,
        reconnect_if_fail: bool,
        state: &State,
    ) -> crate::Result<()> {
        let _refresh = self.refresh.lock().await;
        let settings = crate::state::Settings::get(&state.pool).await?;
        if !settings.discord_rpc {
            return self.clear_activity(true).await;
        }

        let text = match hosting_text(state).await? {
            Some(text) => text,
            None => match state.process_manager.get_all().first() {
                Some(process) => ActivityText::line(fit_line(
                    "Playing ",
                    &process.instance_name,
                )),
                None => ActivityText::line("Idling...".to_string()),
            },
        };
        self.push_activity(
            text.details.as_deref(),
            &text.state,
            reconnect_if_fail,
        )
        .await
    }
}

/// Recomputes the presence with [`DiscordGuard::clear_to_default`] on its own
/// task, so callers neither wait on Discord nor hold their locks while it
/// runs. Failures are logged and leave the previous activity in place.
pub(crate) fn refresh_presence() {
    tokio::spawn(async {
        let refreshed = async {
            let state = State::get().await?;
            state
                .presence
                .discord_rpc
                .clear_to_default(true, &state)
                .await
        }
        .await;
        if let Err(error) = refreshed {
            tracing::warn!(
                error_kind = crate::error_code(&error),
                error = %format!("{error:#}"),
                "refreshing discord presence failed."
            );
        }
    });
}

/// The text lines of an activity: `details` above `state`.
struct ActivityText {
    details: Option<String>,
    state: String,
}

impl ActivityText {
    fn line(state: String) -> Self {
        Self {
            details: None,
            state,
        }
    }
}

/// `Hosting <name>` while a local server is running, with a `Join: <address>`
/// line when it shares an address that fits. With several running servers,
/// the one with the lowest instance ID is shown so the choice stays stable.
async fn hosting_text(state: &State) -> crate::Result<Option<ActivityText>> {
    let Some(instance_id) = state
        .local_servers
        .all_statuses()
        .into_iter()
        .filter(|status| status.state == LocalServerState::Running)
        .map(|status| status.instance_id)
        .min()
    else {
        return Ok(None);
    };
    let Some(instance) =
        instance_rows::get_instance_by_id(&instance_id, &state.pool).await?
    else {
        return Ok(None);
    };

    let hosting = fit_line("Hosting ", &instance.name);
    let server_dir = state.directories.instances_dir().join(&instance.path);
    let address = match crate::api::local_server::read_shared_address(
        server_dir,
    )
    .await
    {
        Ok(address) => address,
        Err(error) => {
            tracing::warn!(
                instance_id,
                error_kind = crate::error_code(&error),
                error = %format!("{error:#}"),
                "reading local server shared address for discord presence failed."
            );
            None
        }
    };
    let join = address
        .map(|address| format!("Join: {address}"))
        .filter(|join| join.len() <= MAX_LINE_BYTES);

    Ok(Some(match join {
        Some(join) => ActivityText {
            details: Some(hosting),
            state: join,
        },
        None => ActivityText::line(hosting),
    }))
}

/// `prefix` followed by `name`, the name cut on a char boundary with an
/// ellipsis when the line would exceed [`MAX_LINE_BYTES`]. The prefix keeps
/// the line above Discord's 2-character minimum, even for an empty name.
fn fit_line(prefix: &str, name: &str) -> String {
    let budget = MAX_LINE_BYTES - prefix.len();
    if name.len() <= budget {
        return format!("{prefix}{name}");
    }
    let cut = name.floor_char_boundary(budget - ELLIPSIS.len_utf8());
    format!("{prefix}{}{ELLIPSIS}", &name[..cut])
}
