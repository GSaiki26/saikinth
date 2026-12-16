//! Ads are removed from Saikinth. The `ads` plugin keeps its commands so the
//! frontend's ad slot and calls stay as they are, but every command succeeds
//! without creating a webview, loading an ad page or touching the network.

use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use theseus::settings;

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::<R>::new("ads")
        .invoke_handler(tauri::generate_handler![
            init_ads_window,
            hide_ads_window,
            update_ads_window_hold,
            show_ads_consent_ui,
            expand_ads_consent_webview,
            open_ads_consent_preferences,
            finish_ads_consent_flow,
            should_show_ads_consent_popup,
            perform_ads_consent_action,
            record_ads_click,
            open_link,
            get_ads_personalization,
            get_ads_debug_state,
            report_ads_debug_state,
        ])
        .build()
}

#[tauri::command]
pub async fn init_ads_window() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn update_ads_window_hold() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn hide_ads_window() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn show_ads_consent_ui() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn expand_ads_consent_webview() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn open_ads_consent_preferences() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn finish_ads_consent_flow() -> crate::api::Result<()> {
    Ok(())
}

/// Always `false`: there is no ad consent to ask for.
#[tauri::command]
pub async fn should_show_ads_consent_popup() -> crate::api::Result<bool> {
    Ok(false)
}

#[tauri::command]
pub async fn perform_ads_consent_action() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn record_ads_click() -> crate::api::Result<()> {
    Ok(())
}

/// Ignored: links only came from the removed ads webview.
#[tauri::command]
pub async fn open_link() -> crate::api::Result<()> {
    Ok(())
}

#[tauri::command]
pub async fn get_ads_personalization() -> crate::api::Result<bool> {
    let res = settings::get().await?;
    Ok(res.personalized_ads)
}

/// Always `None`: no ad page is ever loaded.
#[tauri::command]
pub async fn get_ads_debug_state()
-> crate::api::Result<Option<serde_json::Value>> {
    Ok(None)
}

#[tauri::command]
pub async fn report_ads_debug_state() -> crate::api::Result<()> {
    Ok(())
}
