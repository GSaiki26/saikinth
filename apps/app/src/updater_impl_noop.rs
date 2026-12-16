//! Update commands for builds without the `updater` feature. They behave as
//! if no update is ever available, so the frontend never sees an error.

use crate::api::Result;

#[derive(Default)]
pub struct PendingUpdateData(());

#[tauri::command]
pub fn get_update_size() -> Result<Option<u64>> {
    Ok(None)
}

#[tauri::command]
pub fn enqueue_update_for_installation() -> Result<()> {
    Ok(())
}

#[tauri::command]
pub fn remove_enqueued_update() {}
