use crate::api::Result;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::http::HeaderValue;
use tauri::http::header::ACCEPT;
use tauri::{Manager, ResourceId, Runtime, Webview};
use tauri_plugin_http::reqwest;
use tauri_plugin_http::reqwest::ClientBuilder;
use tauri_plugin_updater::Error;
use tauri_plugin_updater::Update;
use theseus::{
    LoadingBarType, emit_loading, init_loading, launcher_user_agent,
};
use tokio::time::Instant;

/// Bound on the update size request when the update carries no timeout of
/// its own.
const UPDATE_SIZE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an update download may go without receiving any bytes before it
/// is abandoned. Bounds stalls without capping slow but progressing downloads.
const DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct PendingUpdateData(pub Mutex<Option<(Arc<Update>, Vec<u8>)>>);

// Reimplementation of Update::download mostly, minus the actual download part
#[tauri::command]
pub async fn get_update_size<R: Runtime>(
    webview: Webview<R>,
    rid: ResourceId,
) -> Result<Option<u64>> {
    let update = webview.resources_table().get::<Update>(rid)?;

    let mut headers = update.headers.clone();
    if !headers.contains_key(ACCEPT) {
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/octet-stream"),
        );
    }

    let mut request = ClientBuilder::new()
        .user_agent(launcher_user_agent())
        .timeout(update.timeout.unwrap_or(UPDATE_SIZE_TIMEOUT));
    if let Some(ref proxy) = update.proxy {
        let proxy = reqwest::Proxy::all(proxy.as_str())?;
        request = request.proxy(proxy);
    }
    let response = request
        .build()?
        .head(update.download_url.clone())
        .headers(headers)
        .send()
        .await?;

    if !response.status().is_success() {
        return Err(Error::Network(format!(
            "Download request failed with status: {}",
            response.status()
        ))
        .into());
    }

    let content_length = response
        .headers()
        .get("Content-Length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok());

    Ok(content_length)
}

#[tauri::command]
pub async fn enqueue_update_for_installation<R: Runtime>(
    webview: Webview<R>,
    rid: ResourceId,
) -> Result<()> {
    let pending_data = webview.state::<PendingUpdateData>().inner();

    let update = webview.resources_table().get::<Update>(rid)?;

    let progress = init_loading(
        LoadingBarType::LauncherUpdate {
            version: update.version.clone(),
            current_version: update.current_version.clone(),
        },
        1.0,
        "Downloading update...",
    )
    .await?;

    let download_start = Instant::now();
    let update_data = {
        let received = AtomicU64::new(0);
        let download = update.download(
            |chunk_size, total_size| {
                received.fetch_add(chunk_size as u64, Ordering::Relaxed);
                let Some(total_size) = total_size else {
                    return;
                };
                if let Err(e) = emit_loading(
                    &progress,
                    chunk_size as f64 / total_size as f64,
                    None,
                ) {
                    tracing::error!(
                        "Failed to update download progress bar: {e}"
                    );
                }
            },
            || {},
        );
        tokio::pin!(download);
        let mut stall_check = tokio::time::interval_at(
            Instant::now() + DOWNLOAD_STALL_TIMEOUT,
            DOWNLOAD_STALL_TIMEOUT,
        );
        let mut last_received = 0;
        loop {
            tokio::select! {
                result = &mut download => break result?,
                _ = stall_check.tick() => {
                    let now_received = received.load(Ordering::Relaxed);
                    if now_received == last_received {
                        tracing::warn!(
                            error_kind = "network_error",
                            bytes = now_received,
                            timeout_secs = DOWNLOAD_STALL_TIMEOUT.as_secs(),
                            "update download stalled."
                        );
                        return Err(Error::Network(format!(
                            "Update download received no data for {} seconds",
                            DOWNLOAD_STALL_TIMEOUT.as_secs()
                        ))
                        .into());
                    }
                    last_received = now_received;
                }
            }
        }
    };
    let download_duration = download_start.elapsed();
    tracing::info!("Downloaded update in {download_duration:?}");

    pending_data
        .0
        .lock()
        .unwrap()
        .replace((update, update_data));

    Ok(())
}

#[tauri::command]
pub fn remove_enqueued_update<R: Runtime>(webview: Webview<R>) {
    let pending_data = webview.state::<PendingUpdateData>().inner();
    pending_data.0.lock().unwrap().take();
}
