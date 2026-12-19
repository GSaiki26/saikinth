use crate::api::Result;
use serde::Deserialize;
use std::path::Path;
use theseus::install::InstallJobSnapshot;
use theseus::local_server::{
    AccessListAdd, AccessListRemove, LocalServerAccessLists,
    LocalServerDuplicate, ServerProperties, ServerPropertiesWrite,
    ServerProperty,
};
use theseus::prelude::*;

/// The `local-server` plugin: commands to create, install, run and configure
/// local Minecraft servers. Commands are invoked as
/// `plugin:local-server|<command>`.
pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("local-server")
        .invoke_handler(tauri::generate_handler![
            local_server_create,
            local_server_duplicate_from_instance,
            local_server_start,
            local_server_stop,
            local_server_kill,
            local_server_send_command,
            local_server_get_status,
            local_server_list_statuses,
            local_server_get_eula,
            local_server_accept_eula,
            local_server_get_properties,
            local_server_set_properties,
            local_server_enable_content,
            local_server_get_icon,
            local_server_set_icon,
            local_server_remove_icon,
            local_server_get_access_lists,
            local_server_access_add,
            local_server_access_remove,
            local_server_get_shared_address,
            local_server_set_shared_address,
        ])
        .build()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalServerCreateRequest {
    pub name: String,
    pub game_version: String,
    pub loader: ModLoader,
    pub loader_version: Option<String>,
    pub icon_path: Option<String>,
    pub icon_config: Option<IconConfig>,
}

#[tauri::command]
pub async fn local_server_create(
    request: LocalServerCreateRequest,
) -> Result<InstallJobSnapshot> {
    Ok(local_server::create(
        request.name,
        request.game_version,
        request.loader,
        request.loader_version,
        request.icon_path,
        request.icon_config,
    )
    .await?)
}

#[tauri::command]
pub async fn local_server_duplicate_from_instance(
    source_instance_id: String,
    name: Option<String>,
) -> Result<LocalServerDuplicate> {
    Ok(
        local_server::duplicate_from_instance(&source_instance_id, name)
            .await?,
    )
}

#[tauri::command]
pub async fn local_server_start(
    instance_id: String,
) -> Result<LocalServerStatus> {
    Ok(local_server::start(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_stop(
    instance_id: String,
) -> Result<LocalServerStatus> {
    Ok(local_server::stop(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_kill(
    instance_id: String,
) -> Result<LocalServerStatus> {
    Ok(local_server::kill(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_send_command(
    instance_id: String,
    command: String,
) -> Result<()> {
    Ok(local_server::send_command(&instance_id, &command).await?)
}

#[tauri::command]
pub async fn local_server_get_status(
    instance_id: String,
) -> Result<LocalServerStatus> {
    Ok(local_server::get_status(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_list_statuses() -> Result<Vec<LocalServerStatus>> {
    Ok(local_server::list_statuses().await?)
}

#[tauri::command]
pub async fn local_server_get_eula(instance_id: String) -> Result<bool> {
    Ok(local_server::get_eula_accepted(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_accept_eula(instance_id: String) -> Result<()> {
    Ok(local_server::accept_eula(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_get_properties(
    instance_id: String,
) -> Result<ServerProperties> {
    Ok(local_server::get_properties(&instance_id).await?)
}

#[tauri::command]
pub async fn local_server_set_properties(
    instance_id: String,
    properties: Vec<ServerProperty>,
) -> Result<ServerPropertiesWrite> {
    Ok(local_server::set_properties(&instance_id, properties).await?)
}

/// Enables disabled content of a local server, for example the client-only
/// mods listed by its install job. Returns the new content paths.
#[tauri::command]
pub async fn local_server_enable_content(
    instance_id: String,
    paths: Vec<String>,
) -> Result<Vec<String>> {
    Ok(local_server::enable_content(&instance_id, paths).await?)
}

/// The server's `server-icon.png` as a PNG data URL, or `null` without one.
#[tauri::command]
pub async fn local_server_get_icon(
    instance_id: String,
) -> Result<Option<String>> {
    Ok(local_server::get_icon(&instance_id).await?)
}

/// Turns the image at `path` into the 64x64 server icon and returns it as a
/// PNG data URL.
#[tauri::command]
pub async fn local_server_set_icon(
    instance_id: String,
    path: String,
) -> Result<String> {
    Ok(local_server::set_icon(&instance_id, Path::new(&path)).await?)
}

#[tauri::command]
pub async fn local_server_remove_icon(instance_id: String) -> Result<()> {
    Ok(local_server::remove_icon(&instance_id).await?)
}

/// The address members of the server's shared instance join with, or `None`
/// when it shares none.
#[tauri::command]
pub async fn local_server_get_shared_address(
    instance_id: String,
) -> Result<Option<String>> {
    Ok(local_server::get_shared_address(&instance_id).await?)
}

/// Sets the address members join with, or stops sharing one with `None`.
/// Members get it with the next published version.
#[tauri::command]
pub async fn local_server_set_shared_address(
    instance_id: String,
    address: Option<String>,
) -> Result<()> {
    Ok(local_server::set_shared_address(&instance_id, address).await?)
}

/// Whitelist, operators and bans of the server.
#[tauri::command]
pub async fn local_server_get_access_lists(
    instance_id: String,
) -> Result<LocalServerAccessLists> {
    Ok(local_server::get_access_lists(&instance_id).await?)
}

/// Adds a player or IP to an access list, through the console while the
/// server runs.
#[tauri::command]
pub async fn local_server_access_add(
    instance_id: String,
    entry: AccessListAdd,
) -> Result<LocalServerAccessLists> {
    Ok(local_server::access_add(&instance_id, entry).await?)
}

/// Removes a player or IP from an access list, through the console while
/// the server runs.
#[tauri::command]
pub async fn local_server_access_remove(
    instance_id: String,
    entry: AccessListRemove,
) -> Result<LocalServerAccessLists> {
    Ok(local_server::access_remove(&instance_id, entry).await?)
}
