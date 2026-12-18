//! Reads the files a modpack layer declares from its pack archive.

use super::storage::{
    self, DeclaredFile, DeclaredFileKind, LayerSourceType, ModpackLayer,
    PendingDeclarations,
};
use crate::ErrorKind;
use crate::State;
use crate::pack::install_from::CreatePackFile;
use crate::pack::install_mrpack::{PackSide, read_pack};
use crate::state::instances::adapters::sqlite::content_rows;
use crate::state::{CachedEntry, InstanceKind, Version};
use crate::util::fetch::{DownloadMeta, DownloadReason};
use std::collections::HashMap;

/// Layers read per background pass, so a burst of pending layers cannot
/// hold the loop on downloads.
const DECLARATION_REFRESH_BATCH: u32 = 4;

/// Failed reads after which a layer is no longer retried. Layers keep their
/// pre-layer file matching, so giving up only loses override detection.
const MAX_DECLARATION_ATTEMPTS: u32 = 8;

/// Wait after the first failed read; it doubles with each further failure.
const DECLARATION_RETRY_BASE_SECS: i64 = 600;

/// Reads the declarations of layers whose overrides are still unknown. Each
/// layer fails on its own; failures are logged and retried with backoff, up
/// to [`MAX_DECLARATION_ATTEMPTS`] times.
pub(crate) async fn refresh_pending_declarations(
    state: &State,
) -> crate::Result<()> {
    let pending = storage::list_pending_declarations(
        DECLARATION_REFRESH_BATCH,
        MAX_DECLARATION_ATTEMPTS,
        DECLARATION_RETRY_BASE_SECS,
        &state.pool,
    )
    .await?;

    for layer in pending {
        tracing::info!(
            layer_id = %layer.layer_id,
            instance_id = %layer.instance_id,
            version_id = %layer.version_id,
            "refreshing modpack layer declarations..."
        );
        match refresh_layer(&layer, state).await {
            Ok(Some(count)) => tracing::info!(
                layer_id = %layer.layer_id,
                instance_id = %layer.instance_id,
                count,
                "modpack layer declarations refreshed."
            ),
            Ok(None) => tracing::info!(
                layer_id = %layer.layer_id,
                instance_id = %layer.instance_id,
                "modpack layer changed, declarations refresh skipped."
            ),
            Err(error) => {
                let recorded = storage::record_declarations_failure(
                    &layer.layer_id,
                    &layer.version_id,
                    &state.pool,
                )
                .await;
                let attempt = match &recorded {
                    Ok(Some(attempt)) => *attempt,
                    Ok(None) | Err(_) => layer.attempts.saturating_add(1),
                };
                tracing::warn!(
                    layer_id = %layer.layer_id,
                    instance_id = %layer.instance_id,
                    attempt,
                    max_attempts = MAX_DECLARATION_ATTEMPTS,
                    error_kind = crate::error_code(&error),
                    error = %format!("{error:#}"),
                    "modpack layer declarations refresh failed."
                );
                if let Err(record_error) = recorded {
                    tracing::warn!(
                        layer_id = %layer.layer_id,
                        error_kind = crate::error_code(&record_error),
                        error = %format!("{record_error:#}"),
                        "recording modpack layer declarations failure failed."
                    );
                }
            }
        }
    }

    Ok(())
}

/// Returns the number of declared files, or `None` when the layer moved to
/// another pack while its archive was read.
async fn refresh_layer(
    layer: &PendingDeclarations,
    state: &State,
) -> crate::Result<Option<usize>> {
    let (_, file) = fetch_modrinth_pack(&layer.version_id, state).await?;
    let mut parsed =
        read_pack(&file, PackSide::of(layer.instance_kind)).await?;
    let files = parsed.declarations().await?;

    let written = storage::replace_declarations(
        &layer.layer_id,
        &layer.version_id,
        &files,
        &state.pool,
    )
    .await?;

    Ok(written.then_some(files.len()))
}

/// Downloads, or reuses from the content store, the archive of a Modrinth
/// modpack version.
pub(super) async fn fetch_modrinth_pack(
    version_id: &str,
    state: &State,
) -> crate::Result<(Version, CreatePackFile)> {
    let version = CachedEntry::get_version(
        version_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .ok_or_else(|| {
        ErrorKind::InputError(format!("modpack version {version_id} not found"))
    })?;
    let file = version
        .files
        .iter()
        .find(|file| file.primary)
        .or_else(|| version.files.first())
        .ok_or_else(|| {
            ErrorKind::InputError(format!(
                "no files found for modpack version {version_id}"
            ))
        })?;
    let download_meta = DownloadMeta {
        reason: DownloadReason::Modpack,
        game_version: version
            .game_versions
            .first()
            .cloned()
            .unwrap_or_default(),
        loader: version.loaders.first().cloned().unwrap_or_default(),
        dependent_on: Some(version_id.to_string()),
    };
    let archive = crate::util::fetch::fetch_content_file(
        state,
        &[&file.url],
        file.hashes.get("sha512").map(String::as_str),
        Some(u64::from(file.size)),
        Some(&download_meta),
        None,
    )
    .await?;

    Ok((version, CreatePackFile::Downloaded(archive)))
}

/// Completes the declarations of layer 0 before another layer is planned
/// against it, so its files are told apart from the new layer's. Modrinth
/// layers read their pack; imported packs declare the content recorded with
/// their source kind, as their archive is no longer known.
pub(super) async fn complete_layer_zero(
    instance_id: &str,
    instance_kind: InstanceKind,
    layer: &ModpackLayer,
    state: &State,
) -> crate::Result<()> {
    if layer.declarations_complete {
        return Ok(());
    }
    if layer.source_type == LayerSourceType::Modrinth
        && let Some(version_id) = &layer.modrinth_version_id
    {
        refresh_layer(
            &PendingDeclarations {
                layer_id: layer.id.clone(),
                instance_id: instance_id.to_string(),
                instance_kind,
                version_id: version_id.clone(),
                attempts: 0,
            },
            state,
        )
        .await?;
        return Ok(());
    }

    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;
    let source_kind = super::plan::layer_source_kind(layer.source_type);
    let files = content_rows::get_instance_files(instance_id, &state.pool)
        .await?
        .into_iter()
        .map(|file| (file.id.clone(), file))
        .collect::<HashMap<_, _>>();
    let declarations = content_rows::get_content_entries(
        &metadata.applied_content_set.id,
        &state.pool,
    )
    .await?
    .into_iter()
    .filter(|entry| entry.source_kind == source_kind)
    .filter_map(|entry| {
        let file = files.get(entry.file_id.as_deref()?)?;
        Some(DeclaredFile {
            relative_path: super::plan::canonical(&file.relative_path)
                .to_string(),
            kind: DeclaredFileKind::Content,
            sha1: file.sha1.to_ascii_lowercase(),
            sha512: None,
            project_id: entry.project_id,
            version_id: entry.version_id,
            side_unsupported: false,
        })
    })
    .collect::<Vec<_>>();
    storage::record_layer_zero_declarations(
        instance_id,
        &declarations,
        &state.pool,
    )
    .await?;
    Ok(())
}
