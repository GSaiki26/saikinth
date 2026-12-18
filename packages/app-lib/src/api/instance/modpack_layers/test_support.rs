//! Fixtures shared by the modpack layer tests.

use super::storage::{
    DeclaredFile, DeclaredFileKind, LayerSourceType, LayerSyncStatus,
    ModpackLayer,
};
use crate::state::instances::adapters::sqlite::{content_rows, instance_rows};
use crate::state::instances::{
    ContentSet, ContentSetStatus, ContentSourceKind, Instance, InstanceKind,
    InstanceLaunchOverrides, InstanceLink, InstanceMetadata,
    InstanceSyncedOptions, SharedInstanceAttachment, SharedInstanceRole,
};
use crate::state::{
    ContentSetSyncStatus, InstanceInstallStage, LauncherFeatureVersion,
    ModLoader, ReleaseChannel,
};
use sqlx::SqlitePool;

pub(crate) const GAME_VERSION: &str = "1.21.1";

pub(crate) fn instance(id: &str, kind: InstanceKind) -> Instance {
    let now = chrono::Utc::now();
    Instance {
        id: id.to_string(),
        path: id.replace(':', "-"),
        kind,
        applied_content_set_id: Some(content_set_id(id)),
        install_stage: InstanceInstallStage::Installed,
        launcher_feature_version: LauncherFeatureVersion::MOST_RECENT,
        update_channel: ReleaseChannel::Release,
        name: "Test instance".to_string(),
        icon_path: None,
        created: now,
        modified: now,
        last_played: None,
        submitted_time_played: 0,
        recent_time_played: 0,
    }
}

pub(crate) fn content_set_id(instance_id: &str) -> String {
    format!("content-set:{instance_id}")
}

pub(crate) fn content_set(
    instance_id: &str,
    loader: ModLoader,
    loader_version: Option<&str>,
) -> ContentSet {
    let now = chrono::Utc::now();
    ContentSet {
        id: content_set_id(instance_id),
        instance_id: instance_id.to_string(),
        name: "Default".to_string(),
        source_kind: ContentSourceKind::Local,
        status: ContentSetStatus::Available,
        game_version: GAME_VERSION.to_string(),
        protocol_version: None,
        loader,
        loader_version: loader_version.map(str::to_string),
        created: now,
        modified: now,
    }
}

pub(crate) fn metadata(
    link: InstanceLink,
    loader: ModLoader,
    loader_version: Option<&str>,
) -> InstanceMetadata {
    let id = "local:test";
    InstanceMetadata {
        instance: instance(id, InstanceKind::Client),
        icon_config: None,
        applied_content_set: content_set(id, loader, loader_version),
        link,
        shared_instance: None,
        quarantined: false,
        launch_blocked: false,
        content_locked: false,
        group_ids: Vec::new(),
        synced_options: InstanceSyncedOptions::default(),
        launch_overrides: InstanceLaunchOverrides::empty(id.to_string()),
    }
}

pub(crate) fn shared(role: SharedInstanceRole) -> SharedInstanceAttachment {
    SharedInstanceAttachment {
        id: "shared".to_string(),
        role,
        manager_id: None,
        server_manager_name: None,
        server_manager_icon_url: None,
        linked_user_id: None,
        status: ContentSetSyncStatus::UpToDate,
        applied_version: None,
        applied_backtrack_version: None,
        latest_version: None,
        restored_from_remote: false,
    }
}

pub(crate) fn modrinth_link(version_id: &str) -> InstanceLink {
    InstanceLink::ModrinthModpack {
        project_id: "pack".to_string(),
        version_id: version_id.to_string(),
    }
}

pub(crate) fn declared(
    path: &str,
    kind: DeclaredFileKind,
    sha1: &str,
    project_id: Option<&str>,
    version_id: Option<&str>,
) -> DeclaredFile {
    DeclaredFile {
        relative_path: path.to_string(),
        kind,
        sha1: sha1.to_string(),
        sha512: None,
        project_id: project_id.map(str::to_string),
        version_id: version_id.map(str::to_string),
        side_unsupported: false,
    }
}

pub(crate) fn content(
    path: &str,
    sha1: &str,
    project_id: &str,
    version_id: &str,
) -> DeclaredFile {
    declared(
        path,
        DeclaredFileKind::Content,
        sha1,
        Some(project_id),
        Some(version_id),
    )
}

pub(crate) fn override_file(path: &str, sha1: &str) -> DeclaredFile {
    declared(path, DeclaredFileKind::Override, sha1, None, None)
}

pub(crate) fn layer(
    id: &str,
    position: u32,
    source_type: LayerSourceType,
) -> ModpackLayer {
    ModpackLayer {
        id: id.to_string(),
        position,
        source_type,
        modrinth_project_id: Some(format!("{id}-project")),
        modrinth_version_id: Some(format!("{id}-version")),
        local_modpack_id: None,
        local_revision: None,
        name: id.to_string(),
        version_number: None,
        filename: None,
        follow_updates: true,
        sync_status: LayerSyncStatus::UpToDate,
        latest_available: None,
        declarations_complete: true,
    }
}

/// A migrated database on one connection, so every query sees the same
/// in-memory database.
pub(crate) async fn memory_pool() -> SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!().run(&pool).await.unwrap();
    pool
}

/// Inserts an instance with its content set and link, the way creating an
/// instance does.
pub(crate) async fn insert_instance(
    pool: &SqlitePool,
    instance_id: &str,
    kind: InstanceKind,
    link: &InstanceLink,
) {
    let mut tx = pool.begin().await.unwrap();
    instance_rows::insert_instance(&instance(instance_id, kind), &mut tx)
        .await
        .unwrap();
    content_rows::insert_content_set(
        &content_set(instance_id, ModLoader::Fabric, Some("0.16.9")),
        &mut tx,
    )
    .await
    .unwrap();
    instance_rows::upsert_instance_link(instance_id, link, &mut tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Inserts an installed file with its content entry.
pub(crate) async fn insert_file(
    pool: &SqlitePool,
    instance_id: &str,
    relative_path: &str,
    sha1: &str,
    source_kind: &str,
    project_id: Option<&str>,
    version_id: Option<&str>,
) {
    let file_id = format!("instance-file:{instance_id}:{relative_path}");
    sqlx::query(
        "INSERT INTO instance_files (id, instance_id, relative_path, file_name, enabled, sha1, size, added_at, modified_at)
		VALUES (?, ?, ?, ?, 1, ?, 1, 0, 0)",
    )
    .bind(&file_id)
    .bind(instance_id)
    .bind(relative_path)
    .bind(relative_path.rsplit('/').next().unwrap_or(relative_path))
    .bind(sha1)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO instance_content_entries (id, instance_id, content_set_id, file_id, project_type, project_id, version_id, source_kind, server_requirement, client_requirement, added_at, modified_at)
		VALUES (?, ?, ?, ?, 'mod', ?, ?, ?, 'unknown', 'unknown', 0, 0)",
    )
    .bind(format!("content-entry:{file_id}"))
    .bind(instance_id)
    .bind(content_set_id(instance_id))
    .bind(&file_id)
    .bind(project_id)
    .bind(version_id)
    .bind(source_kind)
    .execute(pool)
    .await
    .unwrap();
}
