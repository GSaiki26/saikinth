//! SQLite rows and queries for modpack layers.

use crate::state::InstanceKind;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Executor, Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;

/// Where a modpack layer was imported from.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSourceType {
    Modrinth,
    Local,
    File,
}

impl LayerSourceType {
    /// The value stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::Local => "local",
            Self::File => "file",
        }
    }

    /// Parses a value stored in the database; unknown values are errors.
    pub fn from_stored_str(value: &str) -> crate::Result<Self> {
        match value {
            "modrinth" => Ok(Self::Modrinth),
            "local" => Ok(Self::Local),
            "file" => Ok(Self::File),
            other => Err(unknown_value("modpack layer source type", other)),
        }
    }
}

/// Update state of a modpack layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSyncStatus {
    UpToDate,
    UpdateAvailable,
    Pending,
    Applying,
    NeedsAttention,
    Error,
}

impl LayerSyncStatus {
    /// The value stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UpToDate => "up_to_date",
            Self::UpdateAvailable => "update_available",
            Self::Pending => "pending",
            Self::Applying => "applying",
            Self::NeedsAttention => "needs_attention",
            Self::Error => "error",
        }
    }

    /// Parses a value stored in the database; unknown values are errors.
    pub fn from_stored_str(value: &str) -> crate::Result<Self> {
        match value {
            "up_to_date" => Ok(Self::UpToDate),
            "update_available" => Ok(Self::UpdateAvailable),
            "pending" => Ok(Self::Pending),
            "applying" => Ok(Self::Applying),
            "needs_attention" => Ok(Self::NeedsAttention),
            "error" => Ok(Self::Error),
            other => Err(unknown_value("modpack layer sync status", other)),
        }
    }
}

/// Whether a declared file comes from the pack index or its overrides.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeclaredFileKind {
    Content,
    Override,
}

impl DeclaredFileKind {
    /// The value stored in the database.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Override => "override",
        }
    }

    fn from_stored_str(value: &str) -> crate::Result<Self> {
        match value {
            "content" => Ok(Self::Content),
            "override" => Ok(Self::Override),
            other => Err(unknown_value("modpack layer file kind", other)),
        }
    }
}

/// One modpack applied to an instance. Position 0 mirrors the instance link.
#[derive(Clone, Debug)]
pub(crate) struct ModpackLayer {
    pub id: String,
    pub position: u32,
    pub source_type: LayerSourceType,
    pub modrinth_project_id: Option<String>,
    pub modrinth_version_id: Option<String>,
    pub local_modpack_id: Option<String>,
    pub local_revision: Option<i64>,
    pub name: String,
    pub version_number: Option<String>,
    pub filename: Option<String>,
    pub follow_updates: bool,
    pub sync_status: LayerSyncStatus,
    pub latest_available: Option<String>,
    /// `false` while the layer's overrides are unknown, e.g. for packs
    /// imported before layers existed.
    pub declarations_complete: bool,
}

/// A file a modpack layer installs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DeclaredFile {
    pub relative_path: String,
    pub kind: DeclaredFileKind,
    pub sha1: String,
    pub sha512: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub side_unsupported: bool,
}

/// The source of a layer, as written when the instance link changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LayerSource {
    pub source_type: LayerSourceType,
    pub modrinth_project_id: Option<String>,
    pub modrinth_version_id: Option<String>,
    pub name: Option<String>,
    pub version_number: Option<String>,
    pub filename: Option<String>,
}

impl LayerSource {
    /// Whether `layer` installs the same pack, ignoring its display name.
    fn is_same_pack(&self, layer: &ModpackLayer) -> bool {
        self.source_type == layer.source_type
            && self.modrinth_project_id == layer.modrinth_project_id
            && self.modrinth_version_id == layer.modrinth_version_id
            && self.version_number == layer.version_number
            && self.filename == layer.filename
    }
}

/// A layer waiting for its declarations to be read from its pack.
#[derive(Clone, Debug)]
pub(crate) struct PendingDeclarations {
    pub layer_id: String,
    pub instance_id: String,
    pub instance_kind: InstanceKind,
    pub version_id: String,
    /// Failed reads so far.
    pub attempts: u32,
}

#[derive(sqlx::FromRow)]
struct ModpackLayerRow {
    id: String,
    position: i64,
    source_type: String,
    modrinth_project_id: Option<String>,
    modrinth_version_id: Option<String>,
    local_modpack_id: Option<String>,
    local_revision: Option<i64>,
    name: String,
    version_number: Option<String>,
    filename: Option<String>,
    follow_updates: i64,
    sync_status: String,
    latest_available: Option<String>,
    declarations_complete: i64,
}

impl TryFrom<ModpackLayerRow> for ModpackLayer {
    type Error = crate::Error;

    fn try_from(row: ModpackLayerRow) -> crate::Result<Self> {
        Ok(Self {
            id: row.id,
            position: u32::try_from(row.position).map_err(|_| {
                unknown_value(
                    "modpack layer position",
                    &row.position.to_string(),
                )
            })?,
            source_type: LayerSourceType::from_stored_str(&row.source_type)?,
            modrinth_project_id: row.modrinth_project_id,
            modrinth_version_id: row.modrinth_version_id,
            local_modpack_id: row.local_modpack_id,
            local_revision: row.local_revision,
            name: row.name,
            version_number: row.version_number,
            filename: row.filename,
            follow_updates: row.follow_updates != 0,
            sync_status: LayerSyncStatus::from_stored_str(&row.sync_status)?,
            latest_available: row.latest_available,
            declarations_complete: row.declarations_complete != 0,
        })
    }
}

#[derive(sqlx::FromRow)]
struct DeclaredFileRow {
    layer_id: String,
    relative_path: String,
    kind: String,
    sha1: String,
    sha512: Option<String>,
    project_id: Option<String>,
    version_id: Option<String>,
    side_unsupported: i64,
}

impl TryFrom<DeclaredFileRow> for (String, DeclaredFile) {
    type Error = crate::Error;

    fn try_from(row: DeclaredFileRow) -> crate::Result<Self> {
        Ok((
            row.layer_id,
            DeclaredFile {
                relative_path: row.relative_path,
                kind: DeclaredFileKind::from_stored_str(&row.kind)?,
                sha1: row.sha1,
                sha512: row.sha512,
                project_id: row.project_id,
                version_id: row.version_id,
                side_unsupported: row.side_unsupported != 0,
            },
        ))
    }
}

#[derive(Serialize)]
struct DeclaredFileJson<'a> {
    relative_path: &'a str,
    kind: &'static str,
    sha1: &'a str,
    sha512: Option<&'a str>,
    project_id: Option<&'a str>,
    version_id: Option<&'a str>,
    side_unsupported: bool,
}

/// Layers of an instance, ordered by position.
pub(crate) async fn list_layers<'e, E>(
    instance_id: &str,
    exec: E,
) -> crate::Result<Vec<ModpackLayer>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query_as!(
        ModpackLayerRow,
        "
		SELECT
			id,
			position,
			source_type,
			modrinth_project_id,
			modrinth_version_id,
			local_modpack_id,
			local_revision,
			name,
			version_number,
			filename,
			follow_updates,
			sync_status,
			latest_available,
			declarations_complete
		FROM instance_modpack_layers
		WHERE instance_id = ?
		ORDER BY position ASC
		",
        instance_id,
    )
    .fetch_all(exec)
    .await?;

    rows.into_iter().map(TryInto::try_into).collect()
}

/// Files declared by every layer of an instance, keyed by layer id.
pub(crate) async fn list_declared_files<'e, E>(
    instance_id: &str,
    exec: E,
) -> crate::Result<Vec<(String, DeclaredFile)>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query_as!(
        DeclaredFileRow,
        "
		SELECT
			file.layer_id,
			file.relative_path,
			file.kind,
			file.sha1,
			file.sha512,
			file.project_id,
			file.version_id,
			file.side_unsupported
		FROM instance_modpack_layer_files file
		INNER JOIN instance_modpack_layers layer
			ON layer.id = file.layer_id
		WHERE layer.instance_id = ?
		",
        instance_id,
    )
    .fetch_all(exec)
    .await?;

    rows.into_iter().map(TryInto::try_into).collect()
}

/// Version chosen per project when layers declare different versions.
pub(crate) async fn list_resolutions<'e, E>(
    instance_id: &str,
    exec: E,
) -> crate::Result<HashMap<String, String>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query!(
        "
		SELECT project_id, version_id
		FROM instance_modpack_resolutions
		WHERE instance_id = ?
		",
        instance_id,
    )
    .fetch_all(exec)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.project_id, row.version_id))
        .collect())
}

async fn get_layer_at_position(
    instance_id: &str,
    position: u32,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<Option<ModpackLayer>> {
    let position = i64::from(position);
    let row = sqlx::query_as!(
        ModpackLayerRow,
        "
		SELECT
			id,
			position,
			source_type,
			modrinth_project_id,
			modrinth_version_id,
			local_modpack_id,
			local_revision,
			name,
			version_number,
			filename,
			follow_updates,
			sync_status,
			latest_available,
			declarations_complete
		FROM instance_modpack_layers
		WHERE instance_id = ? AND position = ?
		",
        instance_id,
        position,
    )
    .fetch_optional(&mut **tx)
    .await?;

    row.map(TryInto::try_into).transpose()
}

/// Writes the layer at position 0 from the instance link. A different pack
/// drops the old declarations until they are read from the new pack.
pub(crate) async fn upsert_layer_zero(
    instance_id: &str,
    source: &LayerSource,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    let source_type = source.source_type.as_str();
    let existing = get_layer_at_position(instance_id, 0, tx).await?;

    match existing {
        Some(layer) if source.is_same_pack(&layer) => {
            if let Some(name) = source.name.as_deref() {
                sqlx::query!(
                    "
					UPDATE instance_modpack_layers
					SET name = ?
					WHERE id = ?
					",
                    name,
                    layer.id,
                )
                .execute(&mut **tx)
                .await?;
            }
        }
        Some(layer) => {
            sqlx::query!(
                "
				UPDATE instance_modpack_layers
				SET
					source_type = ?,
					modrinth_project_id = ?,
					modrinth_version_id = ?,
					local_modpack_id = NULL,
					local_revision = NULL,
					name = COALESCE(
						?,
						(SELECT name FROM instances WHERE id = instance_modpack_layers.instance_id)
					),
					version_number = ?,
					filename = ?,
					sync_status = 'up_to_date',
					latest_available = NULL,
					declarations_complete = 0,
					declarations_attempts = 0,
					declarations_failed_at = NULL,
					checked_at = NULL,
					applied_at = ?
				WHERE id = ?
				",
                source_type,
                source.modrinth_project_id,
                source.modrinth_version_id,
                source.name,
                source.version_number,
                source.filename,
                now,
                layer.id,
            )
            .execute(&mut **tx)
            .await?;
            sqlx::query!(
                "
				DELETE FROM instance_modpack_layer_files
				WHERE layer_id = ?
				",
                layer.id,
            )
            .execute(&mut **tx)
            .await?;
        }
        None => {
            let id = new_layer_id();
            sqlx::query!(
                "
				INSERT INTO instance_modpack_layers (
					id,
					instance_id,
					position,
					source_type,
					modrinth_project_id,
					modrinth_version_id,
					name,
					version_number,
					filename,
					declarations_complete,
					applied_at
				)
				VALUES (
					?, ?, 0, ?, ?, ?,
					COALESCE(?, (SELECT name FROM instances WHERE id = ?)),
					?, ?, 0, ?
				)
				",
                id,
                instance_id,
                source_type,
                source.modrinth_project_id,
                source.modrinth_version_id,
                source.name,
                instance_id,
                source.version_number,
                source.filename,
                now,
            )
            .execute(&mut **tx)
            .await?;
        }
    }

    Ok(())
}

/// Removes the layer at position 0 together with its declarations.
pub(crate) async fn delete_layer_zero(
    instance_id: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    sqlx::query!(
        "
		DELETE FROM instance_modpack_layers
		WHERE instance_id = ? AND position = 0
		",
        instance_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Up to `limit` layers whose declarations can be read from a Modrinth
/// version, in random order so a failing layer cannot starve the others.
/// Layers that failed `max_attempts` times are left out; a failed layer
/// waits `base_backoff_secs * 2^(attempts - 1)` before its next try.
pub(crate) async fn list_pending_declarations(
    limit: u32,
    max_attempts: u32,
    base_backoff_secs: i64,
    pool: &SqlitePool,
) -> crate::Result<Vec<PendingDeclarations>> {
    let limit = i64::from(limit);
    let max_attempts = i64::from(max_attempts);
    let now = Utc::now().timestamp();
    let rows = sqlx::query!(
        r#"
		SELECT
			layer.id AS "layer_id!",
			layer.instance_id,
			instances.kind AS "instance_kind!: String",
			layer.modrinth_version_id AS "version_id!",
			layer.declarations_attempts
		FROM instance_modpack_layers layer
		INNER JOIN instances ON instances.id = layer.instance_id
		WHERE layer.declarations_complete = 0
			AND layer.source_type = 'modrinth'
			AND layer.modrinth_version_id IS NOT NULL
			AND layer.declarations_attempts < ?
			AND (
				layer.declarations_failed_at IS NULL
				OR layer.declarations_failed_at
					+ (? << (layer.declarations_attempts - 1)) <= ?
			)
		ORDER BY random()
		LIMIT ?
		"#,
        max_attempts,
        base_backoff_secs,
        now,
        limit,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(PendingDeclarations {
                layer_id: row.layer_id,
                instance_id: row.instance_id,
                instance_kind: InstanceKind::from_stored_str(
                    &row.instance_kind,
                )?,
                version_id: row.version_id,
                attempts: u32::try_from(row.declarations_attempts)
                    .unwrap_or(u32::MAX),
            })
        })
        .collect()
}

/// Counts a failed declarations read for a layer still waiting on the same
/// pack version. Returns the new attempt count, or `None` when the layer
/// changed meanwhile.
pub(crate) async fn record_declarations_failure(
    layer_id: &str,
    version_id: &str,
    pool: &SqlitePool,
) -> crate::Result<Option<u32>> {
    let now = Utc::now().timestamp();
    let attempts = sqlx::query_scalar!(
        "
		UPDATE instance_modpack_layers
		SET
			declarations_attempts = declarations_attempts + 1,
			declarations_failed_at = ?
		WHERE id = ?
			AND modrinth_version_id = ?
			AND declarations_complete = 0
		RETURNING declarations_attempts
		",
        now,
        layer_id,
        version_id,
    )
    .fetch_optional(pool)
    .await?;

    Ok(attempts.map(|attempts| u32::try_from(attempts).unwrap_or(u32::MAX)))
}

/// Replaces a layer's declarations and marks them complete, unless the layer
/// moved to another pack version in the meantime. Returns whether the
/// declarations were written.
pub(crate) async fn replace_declarations(
    layer_id: &str,
    version_id: &str,
    files: &[DeclaredFile],
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let updated = sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET declarations_complete = 1
		WHERE id = ?
			AND modrinth_version_id = ?
			AND declarations_complete = 0
		",
        layer_id,
        version_id,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        tx.rollback().await?;
        return Ok(false);
    }

    write_declarations(layer_id, files, &mut tx).await?;
    tx.commit().await?;

    Ok(true)
}

/// Replaces the declarations of a layer.
async fn write_declarations(
    layer_id: &str,
    files: &[DeclaredFile],
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let files_json = serde_json::to_string(
        &files
            .iter()
            .map(|file| DeclaredFileJson {
                relative_path: &file.relative_path,
                kind: file.kind.as_str(),
                sha1: &file.sha1,
                sha512: file.sha512.as_deref(),
                project_id: file.project_id.as_deref(),
                version_id: file.version_id.as_deref(),
                side_unsupported: file.side_unsupported,
            })
            .collect::<Vec<_>>(),
    )?;

    sqlx::query!(
        "
		DELETE FROM instance_modpack_layer_files
		WHERE layer_id = ?
		",
        layer_id,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "
		INSERT OR REPLACE INTO instance_modpack_layer_files (
			layer_id,
			relative_path,
			kind,
			sha1,
			sha512,
			project_id,
			version_id,
			side_unsupported
		)
		SELECT
			?,
			json_extract(value, '$.relative_path'),
			json_extract(value, '$.kind'),
			json_extract(value, '$.sha1'),
			json_extract(value, '$.sha512'),
			json_extract(value, '$.project_id'),
			json_extract(value, '$.version_id'),
			json_extract(value, '$.side_unsupported')
		FROM json_each(?)
		",
        layer_id,
        files_json,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Records the declarations of layer 0 read while its pack was installed,
/// marking them complete.
pub(crate) async fn record_layer_zero_declarations(
    instance_id: &str,
    files: &[DeclaredFile],
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let layer_id = sqlx::query_scalar!(
        "
		UPDATE instance_modpack_layers
		SET
			declarations_complete = 1,
			declarations_attempts = 0,
			declarations_failed_at = NULL
		WHERE instance_id = ? AND position = 0
		RETURNING id
		",
        instance_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(layer_id) = layer_id else {
        tx.rollback().await?;
        return Ok(false);
    };
    write_declarations(&layer_id, files, &mut tx).await?;
    tx.commit().await?;

    Ok(true)
}

/// A layer added above the existing ones.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct NewLayer {
    pub id: String,
    pub position: u32,
    pub source_type: LayerSourceType,
    pub modrinth_project_id: Option<String>,
    pub modrinth_version_id: Option<String>,
    pub local_modpack_id: Option<String>,
    pub local_revision: Option<i64>,
    pub name: String,
    pub version_number: Option<String>,
    pub filename: Option<String>,
}

impl NewLayer {
    /// A new `modpack-layer:<uuid>` id.
    pub(crate) fn generate_id() -> String {
        new_layer_id()
    }
}

/// Inserts a layer with complete declarations.
pub(crate) async fn insert_layer(
    instance_id: &str,
    layer: &NewLayer,
    files: &[DeclaredFile],
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    let position = i64::from(layer.position);
    let source_type = layer.source_type.as_str();
    sqlx::query!(
        "
		INSERT INTO instance_modpack_layers (
			id,
			instance_id,
			position,
			source_type,
			modrinth_project_id,
			modrinth_version_id,
			local_modpack_id,
			local_revision,
			name,
			version_number,
			filename,
			declarations_complete,
			applied_at
		)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?)
		",
        layer.id,
        instance_id,
        position,
        source_type,
        layer.modrinth_project_id,
        layer.modrinth_version_id,
        layer.local_modpack_id,
        layer.local_revision,
        layer.name,
        layer.version_number,
        layer.filename,
        now,
    )
    .execute(&mut **tx)
    .await?;
    write_declarations(&layer.id, files, tx).await
}

/// Removes a layer above position 0 together with its declarations.
pub(crate) async fn delete_layer(
    instance_id: &str,
    layer_id: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    sqlx::query!(
        "
		DELETE FROM instance_modpack_layers
		WHERE instance_id = ? AND id = ? AND position > 0
		",
        instance_id,
        layer_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Sets the update state of a layer.
pub(crate) async fn set_sync_status<'e, E>(
    layer_id: &str,
    status: LayerSyncStatus,
    exec: E,
) -> crate::Result<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    let status = status.as_str();
    sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET sync_status = ?
		WHERE id = ?
		",
        status,
        layer_id,
    )
    .execute(exec)
    .await?;

    Ok(())
}

/// Records the result of an update check: the newest version or revision
/// the layer can move to, `None` when it is current. Only the up-to-date and
/// update-available states follow the check; others are left for the user
/// to clear. Returns whether anything the user sees changed.
pub(crate) async fn record_update_check(
    layer_id: &str,
    latest_available: Option<&str>,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let now = Utc::now().timestamp();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let Some(current) = sqlx::query!(
        "
		SELECT sync_status, latest_available
		FROM instance_modpack_layers
		WHERE id = ? AND follow_updates = 1
		",
        layer_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        tx.rollback().await?;
        return Ok(false);
    };
    let status = match LayerSyncStatus::from_stored_str(&current.sync_status)? {
        LayerSyncStatus::UpToDate | LayerSyncStatus::UpdateAvailable => {
            if latest_available.is_some() {
                LayerSyncStatus::UpdateAvailable
            } else {
                LayerSyncStatus::UpToDate
            }
        }
        status @ (LayerSyncStatus::Pending
        | LayerSyncStatus::Applying
        | LayerSyncStatus::NeedsAttention
        | LayerSyncStatus::Error) => status,
    };
    let changed = status.as_str() != current.sync_status
        || current.latest_available.as_deref() != latest_available;
    let status = status.as_str();
    sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET sync_status = ?, latest_available = ?, checked_at = ?
		WHERE id = ?
		",
        status,
        latest_available,
        now,
        layer_id,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(changed)
}

/// Turns update checks for a layer on or off. Turning them off clears a
/// pending update. Returns whether the layer exists.
pub(crate) async fn set_follow_updates(
    instance_id: &str,
    layer_id: &str,
    follow: bool,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    let updated = sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET
			follow_updates = ?1,
			sync_status = CASE
				WHEN ?1 = 0 AND sync_status = 'update_available'
					THEN 'up_to_date'
				ELSE sync_status
			END,
			latest_available = CASE
				WHEN ?1 = 0 THEN NULL
				ELSE latest_available
			END
		WHERE instance_id = ?2 AND id = ?3
		",
        follow,
        instance_id,
        layer_id,
    )
    .execute(pool)
    .await?
    .rows_affected();

    Ok(updated > 0)
}

/// Instances with a layer whose updates are checked.
pub(crate) async fn list_followed_instances(
    pool: &SqlitePool,
) -> crate::Result<Vec<String>> {
    Ok(sqlx::query_scalar!(
        "
		SELECT DISTINCT instance_id
		FROM instance_modpack_layers
		WHERE follow_updates = 1 AND source_type IN ('modrinth', 'local')
		"
    )
    .fetch_all(pool)
    .await?)
}

/// Moves a layer to the version or revision an update installed, with its
/// declarations. `sync_status` is what the layer shows afterwards, except
/// that an up-to-date layer updated to an older target than the newest
/// known one keeps its update available.
pub(crate) async fn record_layer_update(
    instance_id: &str,
    layer: &NewLayer,
    files: &[DeclaredFile],
    sync_status: LayerSyncStatus,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    let sync_status = sync_status.as_str();
    let applied_version = layer
        .modrinth_version_id
        .clone()
        .or_else(|| layer.local_revision.map(|revision| revision.to_string()));
    sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET
			modrinth_version_id = ?1,
			local_revision = ?2,
			name = ?3,
			version_number = ?4,
			sync_status = CASE
				WHEN ?5 = 'up_to_date'
					AND latest_available IS NOT NULL
					AND latest_available IS NOT ?6
					THEN 'update_available'
				ELSE ?5
			END,
			latest_available = CASE
				WHEN latest_available = ?6 THEN NULL
				ELSE latest_available
			END,
			declarations_complete = 1,
			declarations_attempts = 0,
			declarations_failed_at = NULL,
			applied_at = ?7
		WHERE instance_id = ?8 AND id = ?9
		",
        layer.modrinth_version_id,
        layer.local_revision,
        layer.name,
        layer.version_number,
        sync_status,
        applied_version,
        now,
        instance_id,
        layer.id,
    )
    .execute(&mut **tx)
    .await?;
    write_declarations(&layer.id, files, tx).await
}

/// Who chose the version a resolution row pins.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResolutionDecider {
    Auto,
    User,
}

impl ResolutionDecider {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::User => "user",
        }
    }

    fn from_stored_str(value: &str) -> crate::Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "user" => Ok(Self::User),
            other => Err(unknown_value("modpack resolution decider", other)),
        }
    }
}

/// The version chosen for a project several layers declare.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Resolution {
    pub project_id: String,
    pub version_id: String,
    pub decided_by: ResolutionDecider,
    pub inputs_key: String,
}

/// Resolution rows of an instance, keyed by project id.
pub(crate) async fn list_resolution_rows<'e, E>(
    instance_id: &str,
    exec: E,
) -> crate::Result<HashMap<String, Resolution>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query!(
        "
		SELECT project_id, version_id, decided_by, inputs_key
		FROM instance_modpack_resolutions
		WHERE instance_id = ?
		",
        instance_id,
    )
    .fetch_all(exec)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok((
                row.project_id.clone(),
                Resolution {
                    project_id: row.project_id,
                    version_id: row.version_id,
                    decided_by: ResolutionDecider::from_stored_str(
                        &row.decided_by,
                    )?,
                    inputs_key: row.inputs_key,
                },
            ))
        })
        .collect()
}

/// Writes the version chosen for a project.
pub(crate) async fn upsert_resolution(
    instance_id: &str,
    resolution: &Resolution,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let decided_by = resolution.decided_by.as_str();
    sqlx::query!(
        "
		INSERT INTO instance_modpack_resolutions (
			instance_id,
			project_id,
			version_id,
			decided_by,
			inputs_key
		)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT (instance_id, project_id) DO UPDATE SET
			version_id = excluded.version_id,
			decided_by = excluded.decided_by,
			inputs_key = excluded.inputs_key
		",
        instance_id,
        resolution.project_id,
        resolution.version_id,
        decided_by,
        resolution.inputs_key,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Drops the resolution of a project no longer declared in several versions.
pub(crate) async fn delete_resolution(
    instance_id: &str,
    project_id: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    sqlx::query!(
        "
		DELETE FROM instance_modpack_resolutions
		WHERE instance_id = ? AND project_id = ?
		",
        instance_id,
        project_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Records the content at `paths` as local content, so pack installs that
/// clear modpack content by source kind leave the files of a removed layer
/// alone.
pub(crate) async fn release_layer_files(
    instance_id: &str,
    content_set_id: &str,
    paths: &[String],
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let paths = serde_json::to_string(paths)?;
    let modified_at = Utc::now().timestamp();
    sqlx::query!(
        "
		UPDATE instance_content_entries
		SET source_kind = 'local', modified_at = ?
		WHERE content_set_id = ?
			AND source_kind IN ('modrinth_modpack', 'imported_modpack')
			AND file_id IN (
				SELECT id
				FROM instance_files
				WHERE instance_id = ?
					AND (
						CASE
							WHEN relative_path LIKE '%.disabled'
								THEN substr(relative_path, 1, length(relative_path) - 9)
							ELSE relative_path
						END
					) IN (SELECT value FROM json_each(?))
			)
		",
        modified_at,
        content_set_id,
        instance_id,
        paths,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Owner kind of the store references that keep the archives of layers
/// imported from a pack file, owned by the layer id.
pub(crate) const LAYER_ARCHIVE_OWNER_KIND: &str = "modpack_layer_archive";

/// Releases the archives of file layers that no longer exist. Removals and
/// instance deletions leave them for this, so a rolled-back removal keeps
/// its archive.
pub(crate) async fn release_orphaned_archives(
    pool: &SqlitePool,
) -> crate::Result<u64> {
    Ok(sqlx::query!(
        "
		DELETE FROM store_retained_refs
		WHERE owner_kind = ?
			AND owner_id NOT IN (SELECT id FROM instance_modpack_layers)
		",
        LAYER_ARCHIVE_OWNER_KIND,
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// Every modpack layer row of an instance, with its declarations and
/// resolutions, as kept for rolling back a failed install job.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LayerSnapshot {
    /// The layer rows as a JSON array of column objects.
    layers: String,
    /// Declarations keyed by layer id.
    files: HashMap<String, Vec<DeclaredFile>>,
    resolutions: Vec<Resolution>,
}

/// Reads the layer rows of an instance for a later [`restore_layers`].
pub(crate) async fn snapshot_layers(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<LayerSnapshot> {
    let mut tx = pool.begin().await?;
    let layers = sqlx::query_scalar!(
        r#"
		SELECT COALESCE(json_group_array(json_object(
			'id', id,
			'position', position,
			'source_type', source_type,
			'modrinth_project_id', modrinth_project_id,
			'modrinth_version_id', modrinth_version_id,
			'local_modpack_id', local_modpack_id,
			'local_revision', local_revision,
			'name', name,
			'version_number', version_number,
			'filename', filename,
			'follow_updates', follow_updates,
			'sync_status', sync_status,
			'latest_available', latest_available,
			'declarations_complete', declarations_complete,
			'declarations_attempts', declarations_attempts,
			'declarations_failed_at', declarations_failed_at,
			'checked_at', checked_at,
			'applied_at', applied_at
		)), '[]') AS "layers!: String"
		FROM instance_modpack_layers
		WHERE instance_id = ?
		"#,
        instance_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    let mut files = HashMap::<String, Vec<DeclaredFile>>::new();
    for (layer_id, file) in list_declared_files(instance_id, &mut *tx).await? {
        files.entry(layer_id).or_default().push(file);
    }
    let resolutions = list_resolution_rows(instance_id, &mut *tx)
        .await?
        .into_values()
        .collect();
    tx.commit().await?;

    Ok(LayerSnapshot {
        layers,
        files,
        resolutions,
    })
}

/// Replaces the layer rows, declarations and resolutions of an instance with
/// a snapshot. A local modpack deleted since the snapshot is dropped from
/// the layer, as its deletion would have done.
pub(crate) async fn restore_layers(
    instance_id: &str,
    snapshot: &LayerSnapshot,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    sqlx::query!(
        "
		DELETE FROM instance_modpack_layers
		WHERE instance_id = ?
		",
        instance_id,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "
		DELETE FROM instance_modpack_resolutions
		WHERE instance_id = ?
		",
        instance_id,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "
		INSERT INTO instance_modpack_layers (
			id,
			instance_id,
			position,
			source_type,
			modrinth_project_id,
			modrinth_version_id,
			local_modpack_id,
			local_revision,
			name,
			version_number,
			filename,
			follow_updates,
			sync_status,
			latest_available,
			declarations_complete,
			declarations_attempts,
			declarations_failed_at,
			checked_at,
			applied_at
		)
		SELECT
			json_extract(value, '$.id'),
			?,
			json_extract(value, '$.position'),
			json_extract(value, '$.source_type'),
			json_extract(value, '$.modrinth_project_id'),
			json_extract(value, '$.modrinth_version_id'),
			(
				SELECT id
				FROM local_modpacks
				WHERE id = json_extract(value, '$.local_modpack_id')
			),
			json_extract(value, '$.local_revision'),
			json_extract(value, '$.name'),
			json_extract(value, '$.version_number'),
			json_extract(value, '$.filename'),
			json_extract(value, '$.follow_updates'),
			json_extract(value, '$.sync_status'),
			json_extract(value, '$.latest_available'),
			json_extract(value, '$.declarations_complete'),
			json_extract(value, '$.declarations_attempts'),
			json_extract(value, '$.declarations_failed_at'),
			json_extract(value, '$.checked_at'),
			json_extract(value, '$.applied_at')
		FROM json_each(?)
		",
        instance_id,
        snapshot.layers,
    )
    .execute(&mut **tx)
    .await?;

    for (layer_id, files) in &snapshot.files {
        write_declarations(layer_id, files, tx).await?;
    }
    for resolution in &snapshot.resolutions {
        upsert_resolution(instance_id, resolution, tx).await?;
    }

    Ok(())
}

fn new_layer_id() -> String {
    format!("modpack-layer:{}", uuid::Uuid::new_v4())
}

fn unknown_value(kind: &str, value: &str) -> crate::Error {
    crate::ErrorKind::InputError(format!("unknown {kind} {value}")).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::test_support::{
        insert_file, insert_instance, memory_pool, modrinth_link, override_file,
    };
    use crate::state::InstanceLink;

    const INSTANCE: &str = "local:storage";

    async fn layer_zero(pool: &SqlitePool) -> ModpackLayer {
        list_layers(INSTANCE, pool).await.unwrap().remove(0)
    }

    async fn set_failure(pool: &SqlitePool, attempts: i64, seconds_ago: i64) {
        sqlx::query(
            "UPDATE instance_modpack_layers SET declarations_attempts = ?, declarations_failed_at = ? WHERE instance_id = ?",
        )
        .bind(attempts)
        .bind(Utc::now().timestamp() - seconds_ago)
        .bind(INSTANCE)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn pending(pool: &SqlitePool) -> usize {
        list_pending_declarations(4, 8, 600, pool)
            .await
            .unwrap()
            .len()
    }

    fn new_layer(id: &str, position: u32) -> NewLayer {
        NewLayer {
            id: id.to_string(),
            position,
            source_type: LayerSourceType::Modrinth,
            modrinth_project_id: Some("upper".to_string()),
            modrinth_version_id: Some("upper-1".to_string()),
            local_modpack_id: None,
            local_revision: None,
            name: "Upper".to_string(),
            version_number: Some("1".to_string()),
            filename: None,
        }
    }

    async fn insert_upper(pool: &SqlitePool, layer: &NewLayer) {
        let mut tx = pool.begin().await.unwrap();
        insert_layer(
            INSTANCE,
            layer,
            &[override_file("config/u.toml", "u")],
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn status(
        pool: &SqlitePool,
        layer_id: &str,
    ) -> (String, Option<String>) {
        sqlx::query_as(
            "SELECT sync_status, latest_available FROM instance_modpack_layers WHERE id = ?",
        )
        .bind(layer_id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    #[test]
    fn stored_enums_round_trip_strictly() {
        for value in [
            LayerSourceType::Modrinth,
            LayerSourceType::Local,
            LayerSourceType::File,
        ] {
            assert_eq!(
                LayerSourceType::from_stored_str(value.as_str()).unwrap(),
                value
            );
        }
        for value in [
            LayerSyncStatus::UpToDate,
            LayerSyncStatus::UpdateAvailable,
            LayerSyncStatus::Pending,
            LayerSyncStatus::Applying,
            LayerSyncStatus::NeedsAttention,
            LayerSyncStatus::Error,
        ] {
            assert_eq!(
                LayerSyncStatus::from_stored_str(value.as_str()).unwrap(),
                value
            );
        }
        for value in [DeclaredFileKind::Content, DeclaredFileKind::Override] {
            assert_eq!(
                DeclaredFileKind::from_stored_str(value.as_str()).unwrap(),
                value
            );
        }
        for value in [ResolutionDecider::Auto, ResolutionDecider::User] {
            assert_eq!(
                ResolutionDecider::from_stored_str(value.as_str()).unwrap(),
                value
            );
        }
        assert!(LayerSourceType::from_stored_str("Modrinth").is_err());
        assert!(LayerSyncStatus::from_stored_str("").is_err());
        assert!(DeclaredFileKind::from_stored_str("pack").is_err());
        assert!(ResolutionDecider::from_stored_str("system").is_err());
    }

    #[tokio::test]
    async fn pending_declarations_back_off_and_give_up() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let found = list_pending_declarations(4, 8, 600, &pool).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version_id, "v1");
        assert_eq!(found[0].instance_kind, InstanceKind::Client);
        assert_eq!(found[0].attempts, 0);

        let layer = layer_zero(&pool).await;
        assert_eq!(
            record_declarations_failure(&layer.id, "v1", &pool)
                .await
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            record_declarations_failure(&layer.id, "other", &pool)
                .await
                .unwrap(),
            None
        );
        assert_eq!(pending(&pool).await, 0, "waits after a failure");
        assert_eq!(
            list_pending_declarations(4, 8, 0, &pool)
                .await
                .unwrap()
                .len(),
            1
        );

        set_failure(&pool, 1, 600).await;
        assert_eq!(pending(&pool).await, 1);
        set_failure(&pool, 2, 600).await;
        assert_eq!(pending(&pool).await, 0, "the wait doubles");
        set_failure(&pool, 2, 1200).await;
        assert_eq!(pending(&pool).await, 1);
        set_failure(&pool, 4, 4700).await;
        assert_eq!(pending(&pool).await, 0);
        set_failure(&pool, 4, 4800).await;
        assert_eq!(pending(&pool).await, 1);
        set_failure(&pool, 8, 1_000_000).await;
        assert_eq!(pending(&pool).await, 0, "gives up after max attempts");
        assert_eq!(
            list_pending_declarations(4, 9, 600, &pool)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn only_incomplete_modrinth_layers_are_pending() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::LocalServer,
            &InstanceLink::ImportedModpack {
                project_id: None,
                version_id: None,
                name: Some("Pack".to_string()),
                version_number: None,
                filename: None,
            },
        )
        .await;
        assert_eq!(pending(&pool).await, 0, "file layers are never pending");

        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::LocalServer,
            &modrinth_link("v1"),
        )
        .await;
        let found = list_pending_declarations(4, 8, 600, &pool).await.unwrap();
        assert_eq!(found[0].instance_kind, InstanceKind::LocalServer);
        assert!(
            replace_declarations(
                &found[0].layer_id,
                "v1",
                &[override_file("config/a.toml", "a")],
                &pool
            )
            .await
            .unwrap()
        );
        assert_eq!(pending(&pool).await, 0);
        assert!(
            !replace_declarations(&found[0].layer_id, "v1", &[], &pool)
                .await
                .unwrap(),
            "complete declarations are not replaced"
        );
        let declared = list_declared_files(INSTANCE, &pool).await.unwrap();
        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0].1.relative_path, "config/a.toml");
        assert_eq!(declared[0].1.kind, DeclaredFileKind::Override);
        assert!(layer_zero(&pool).await.declarations_complete);
    }

    #[tokio::test]
    async fn declarations_for_another_version_are_dropped() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let layer = layer_zero(&pool).await;
        assert!(
            !replace_declarations(&layer.id, "v0", &[], &pool)
                .await
                .unwrap()
        );
        assert!(!layer_zero(&pool).await.declarations_complete);

        set_failure(&pool, 3, 0).await;
        assert!(
            record_layer_zero_declarations(
                INSTANCE,
                &[override_file("config/z.toml", "z")],
                &pool
            )
            .await
            .unwrap()
        );
        let (attempts, failed_at): (i64, Option<i64>) = sqlx::query_as(
            "SELECT declarations_attempts, declarations_failed_at FROM instance_modpack_layers WHERE id = ?",
        )
        .bind(&layer.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((attempts, failed_at), (0, None));
        assert!(
            !record_layer_zero_declarations("local:missing", &[], &pool)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn layer_zero_follows_the_pack_it_mirrors() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let original = layer_zero(&pool).await;
        assert_eq!(original.position, 0);
        assert_eq!(original.source_type, LayerSourceType::Modrinth);
        assert_eq!(original.name, "Test instance");
        assert!(!original.declarations_complete);
        assert!(
            record_layer_zero_declarations(
                INSTANCE,
                &[override_file("config/a.toml", "a")],
                &pool
            )
            .await
            .unwrap()
        );

        let same = LayerSource {
            source_type: LayerSourceType::Modrinth,
            modrinth_project_id: Some("pack".to_string()),
            modrinth_version_id: Some("v1".to_string()),
            name: Some("Renamed".to_string()),
            version_number: None,
            filename: None,
        };
        let mut tx = pool.begin().await.unwrap();
        upsert_layer_zero(INSTANCE, &same, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        let renamed = layer_zero(&pool).await;
        assert_eq!(renamed.id, original.id);
        assert_eq!(renamed.name, "Renamed");
        assert!(renamed.declarations_complete);
        assert_eq!(
            list_declared_files(INSTANCE, &pool).await.unwrap().len(),
            1
        );

        let next = LayerSource {
            modrinth_version_id: Some("v2".to_string()),
            name: None,
            ..same
        };
        let mut tx = pool.begin().await.unwrap();
        upsert_layer_zero(INSTANCE, &next, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        let moved = layer_zero(&pool).await;
        assert_eq!(moved.id, original.id);
        assert_eq!(moved.modrinth_version_id.as_deref(), Some("v2"));
        assert_eq!(moved.name, "Test instance");
        assert!(!moved.declarations_complete);
        assert!(
            list_declared_files(INSTANCE, &pool)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn update_checks_only_move_between_checked_states() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let upper = new_layer("modpack-layer:upper", 1);
        insert_upper(&pool, &upper).await;

        assert!(
            record_update_check(&upper.id, Some("upper-2"), &pool)
                .await
                .unwrap()
        );
        assert_eq!(
            status(&pool, &upper.id).await,
            ("update_available".to_string(), Some("upper-2".to_string()))
        );
        assert!(
            !record_update_check(&upper.id, Some("upper-2"), &pool)
                .await
                .unwrap()
        );
        assert!(record_update_check(&upper.id, None, &pool).await.unwrap());
        assert_eq!(
            status(&pool, &upper.id).await,
            ("up_to_date".to_string(), None)
        );

        set_sync_status(&upper.id, LayerSyncStatus::NeedsAttention, &pool)
            .await
            .unwrap();
        assert!(
            record_update_check(&upper.id, Some("upper-3"), &pool)
                .await
                .unwrap()
        );
        assert_eq!(
            status(&pool, &upper.id).await,
            ("needs_attention".to_string(), Some("upper-3".to_string()))
        );

        set_sync_status(&upper.id, LayerSyncStatus::UpdateAvailable, &pool)
            .await
            .unwrap();
        assert!(
            set_follow_updates(INSTANCE, &upper.id, false, &pool)
                .await
                .unwrap()
        );
        assert_eq!(
            status(&pool, &upper.id).await,
            ("up_to_date".to_string(), None)
        );
        assert!(
            !record_update_check(&upper.id, Some("upper-4"), &pool)
                .await
                .unwrap()
        );
        assert!(
            !set_follow_updates("local:other", &upper.id, true, &pool)
                .await
                .unwrap()
        );

        assert_eq!(
            list_followed_instances(&pool).await.unwrap(),
            [INSTANCE.to_string()],
            "layer 0 is still followed"
        );
    }

    #[tokio::test]
    async fn an_update_to_an_older_target_keeps_the_newer_one_available() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let upper = new_layer("modpack-layer:upper", 1);
        insert_upper(&pool, &upper).await;
        record_update_check(&upper.id, Some("upper-3"), &pool)
            .await
            .unwrap();

        let updated = NewLayer {
            modrinth_version_id: Some("upper-2".to_string()),
            ..upper.clone()
        };
        let mut tx = pool.begin().await.unwrap();
        record_layer_update(
            INSTANCE,
            &updated,
            &[],
            LayerSyncStatus::UpToDate,
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            status(&pool, &upper.id).await,
            ("update_available".to_string(), Some("upper-3".to_string()))
        );

        let latest = NewLayer {
            modrinth_version_id: Some("upper-3".to_string()),
            ..upper
        };
        let mut tx = pool.begin().await.unwrap();
        record_layer_update(
            INSTANCE,
            &latest,
            &[],
            LayerSyncStatus::UpToDate,
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            status(&pool, &latest.id).await,
            ("up_to_date".to_string(), None)
        );
    }

    #[tokio::test]
    async fn only_upper_layers_are_deleted_by_id() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let zero = layer_zero(&pool).await;
        let mut tx = pool.begin().await.unwrap();
        delete_layer(INSTANCE, &zero.id, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(list_layers(INSTANCE, &pool).await.unwrap().len(), 1);

        let upper = new_layer("modpack-layer:upper", 1);
        insert_upper(&pool, &upper).await;
        let mut tx = pool.begin().await.unwrap();
        delete_layer(INSTANCE, &upper.id, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(list_layers(INSTANCE, &pool).await.unwrap().len(), 1);
        assert!(
            list_declared_files(INSTANCE, &pool)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn released_files_become_local_content() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        insert_file(
            &pool,
            INSTANCE,
            "mods/a.jar.disabled",
            "a",
            "modrinth_modpack",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            INSTANCE,
            "mods/b.jar",
            "b",
            "imported_modpack",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            INSTANCE,
            "mods/c.jar",
            "c",
            "modrinth_modpack",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            INSTANCE,
            "mods/d.jar",
            "d",
            "shared_instance",
            None,
            None,
        )
        .await;
        let mut tx = pool.begin().await.unwrap();
        release_layer_files(
            INSTANCE,
            &crate::api::instance::modpack_layers::test_support::content_set_id(
                INSTANCE,
            ),
            &[
                "mods/a.jar".to_string(),
                "mods/b.jar".to_string(),
                "mods/d.jar".to_string(),
            ],
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let kinds: Vec<(String, String)> = sqlx::query_as(
            "SELECT file.relative_path, entry.source_kind FROM instance_content_entries entry
			INNER JOIN instance_files file ON file.id = entry.file_id ORDER BY file.relative_path",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let kinds = kinds
            .iter()
            .map(|(path, kind)| (path.as_str(), kind.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                ("mods/a.jar.disabled", "local"),
                ("mods/b.jar", "local"),
                ("mods/c.jar", "modrinth_modpack"),
                ("mods/d.jar", "shared_instance"),
            ]
        );
    }

    #[tokio::test]
    async fn resolutions_are_upserted_and_deleted() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        let mut resolution = Resolution {
            project_id: "P".to_string(),
            version_id: "v1".to_string(),
            decided_by: ResolutionDecider::Auto,
            inputs_key: "k1".to_string(),
        };
        for version in ["v1", "v2"] {
            resolution.version_id = version.to_string();
            let mut tx = pool.begin().await.unwrap();
            upsert_resolution(INSTANCE, &resolution, &mut tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
        let rows = list_resolution_rows(INSTANCE, &pool).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["P"].version_id, "v2");
        assert_eq!(rows["P"].decided_by, ResolutionDecider::Auto);
        assert_eq!(list_resolutions(INSTANCE, &pool).await.unwrap()["P"], "v2");
        let mut tx = pool.begin().await.unwrap();
        delete_resolution(INSTANCE, "P", &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert!(list_resolutions(INSTANCE, &pool).await.unwrap().is_empty());
    }
}
