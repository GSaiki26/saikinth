//! The address players join a local server with, shared with the members of
//! its shared instance. It is kept as the server list (`servers.dat`) in the
//! server folder. Publishing shares it by default, including the automatic
//! publish on the first invite, so members get the server listed in their
//! instance. The owner can leave it out, in which case members keep their own
//! server list. Making the address reachable (port forwarding, tunnels) is up
//! to the server's owner.
use super::{local_server_context, read_server_file_bytes};
use crate::ErrorKind;
use crate::State;
use crate::api::instance::LOCAL_SERVER_SHARED_SERVERS_FILE;
use crate::api::instance::synced_servers::{
    server_data, servers_from_bytes, servers_to_bytes,
};
use crate::state::LocalServerState;
use crate::util::fetch;
use crate::util::io::IOError;
use anyhow::bail;
use std::path::{Path, PathBuf};

/// Longest address accepted, the longest DNS name plus a port.
const MAX_ADDRESS_CHARS: usize = 259;

/// The shared address, or `None` when the server shares none.
#[tracing::instrument]
pub async fn get_shared_address(
    instance_id: &str,
) -> crate::Result<Option<String>> {
    let state = State::get().await?;
    let context = local_server_context(instance_id, &state).await?;
    read_shared_address(
        state
            .directories
            .instances_dir()
            .join(context.instance.path),
    )
    .await
}

/// The shared address kept in `server_dir`, or `None` when it shares none.
pub(crate) async fn read_shared_address(
    server_dir: PathBuf,
) -> crate::Result<Option<String>> {
    let Some(bytes) =
        read_server_file_bytes(server_dir, LOCAL_SERVER_SHARED_SERVERS_FILE)
            .await?
    else {
        return Ok(None);
    };
    Ok(servers_from_bytes(bytes)?
        .first()
        .and_then(|server| server.get::<_, &str>("ip").ok())
        .map(str::to_string))
}

/// Sets the address members join with, listed under the server's name, or
/// stops sharing one with `None`. Members get the change with the next
/// published version, which replaces their server list.
#[tracing::instrument(skip(address))]
pub async fn set_shared_address(
    instance_id: &str,
    address: Option<String>,
) -> crate::Result<()> {
    let state = State::get().await?;
    let context = local_server_context(instance_id, &state).await?;
    let path = state
        .directories
        .instances_dir()
        .join(context.instance.path)
        .join(LOCAL_SERVER_SHARED_SERVERS_FILE);

    let Some(address) = address else {
        return clear_shared_address(instance_id, &path, &state).await;
    };

    tracing::info!("setting local server shared address...");
    let address = validated_address(&address).inspect_err(log_failure)?;
    let bytes = servers_to_bytes(&[server_data(
        context.instance.name,
        address.to_string(),
        None,
    )])?;
    fetch::write_atomic(&path, &bytes, &state.io_semaphore)
        .await
        .inspect_err(log_failure)?;
    tracing::info!(bytes = bytes.len(), "local server shared address set.");
    refresh_presence_if_running(instance_id, &state);
    Ok(())
}

/// Replaces the shared list with an empty one rather than deleting it, so
/// the next publish empties the copy members already have. Nothing in the
/// publish protocol removes a file from members.
async fn clear_shared_address(
    instance_id: &str,
    path: &Path,
    state: &State,
) -> crate::Result<()> {
    let exists = tokio::fs::try_exists(path)
        .await
        .map_err(|error| IOError::with_path(error, path).into())
        .inspect_err(log_failure)?;
    if !exists {
        return Ok(());
    }
    tracing::info!("clearing local server shared address...");
    let bytes = servers_to_bytes(&[])?;
    fetch::write_atomic(path, &bytes, &state.io_semaphore)
        .await
        .inspect_err(log_failure)?;
    tracing::info!(bytes = bytes.len(), "local server shared address cleared.");
    refresh_presence_if_running(instance_id, state);
    Ok(())
}

/// The hosting presence shows the shared address, so it follows a change
/// while the server is running.
fn refresh_presence_if_running(instance_id: &str, state: &State) {
    if state.local_servers.status(instance_id).state
        == LocalServerState::Running
    {
        crate::state::refresh_presence();
    }
}

fn log_failure(error: &crate::Error) {
    tracing::warn!(
        error_kind = crate::error_code(error),
        %error,
        "changing local server shared address failed."
    );
}

/// The trimmed address when it is `host`, `host:port`, `[ipv6]` or
/// `[ipv6]:port`, the forms Minecraft's multiplayer screen accepts.
fn validated_address(address: &str) -> crate::Result<&str> {
    let address = address.trim();
    if address.is_empty()
        || address.chars().count() > MAX_ADDRESS_CHARS
        || address.chars().any(|c| c.is_whitespace() || c.is_control())
        || !has_valid_port(address)
    {
        bail!(ErrorKind::InvalidServerAddress);
    }
    Ok(address)
}

fn has_valid_port(address: &str) -> bool {
    let port = match address.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once(']') {
            Some((host, rest)) if !host.is_empty() => {
                if rest.is_empty() {
                    return true;
                }
                match rest.strip_prefix(':') {
                    Some(port) => port,
                    None => return false,
                }
            }
            Some(_) | None => return false,
        },
        None => match address.rsplit_once(':') {
            None => return true,
            Some((host, _)) if host.contains(':') => {
                return address.parse::<std::net::Ipv6Addr>().is_ok();
            }
            Some(("", _)) => return false,
            Some((_, port)) => port,
        },
    };
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}
