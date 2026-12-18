//! Local modpacks: packs published from an instance, kept by the app as
//! numbered revisions that other instances import and follow.

mod storage;

pub(crate) use self::storage::LocalModpack;

use super::export_mrpack::{
    MrpackExtras, MrpackSelection, validate_export_destination,
    write_instance_mrpack,
};
use super::modpack_layers::{LayerSourceType, list_layers};
use crate::ErrorKind;
use crate::State;
use crate::pack::install_from::CreatePackFile;
use crate::state::InstanceKind;
use crate::util::fetch::DownloadedFile;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use storage::{LocalModpackRevision, NewRevision};

/// File at the archive root naming the local pack and the layers it was
/// built from (decision #10).
pub(crate) const SAIKINTH_PACK_FILE: &str = "saikinth-pack.json";

/// Upper bound on an imported archive's [`SAIKINTH_PACK_FILE`].
pub(crate) const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Owner kind of the store references that keep revision archives.
const REVISION_OWNER_KIND: &str = "local_modpack_revision";

/// A published revision.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedLocalModpack {
    pub id: String,
    pub revision: i64,
}

/// A local modpack as listed for import.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModpackSummary {
    pub id: String,
    pub name: String,
    pub latest_revision: i64,
    pub source_instance_id: Option<String>,
    pub game_version: String,
    pub loader: String,
}

/// Contents of [`SAIKINTH_PACK_FILE`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaikinthPack {
    pub id: String,
    pub revision: i64,
    pub name: String,
    #[serde(default)]
    pub layers: Vec<SaikinthPackLayer>,
}

/// A layer of the instance a local pack was published from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaikinthPackLayer {
    pub source_type: LayerSourceType,
    pub name: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub local_modpack_id: Option<String>,
    pub revision: Option<i64>,
}

/// A revision's stored archive.
pub(crate) struct RevisionArchive {
    pub pack: LocalModpack,
    pub revision: LocalModpackRevision,
    pub archive: CreatePackFile,
}

/// Publishes the instance as a new local modpack, or as the next revision
/// of `local_modpack_id`. Revisions are only made here (decision #9);
/// layers following an older revision are marked as having an update.
#[tracing::instrument(skip(included, excluded))]
pub async fn publish(
    instance_id: &str,
    local_modpack_id: Option<String>,
    name: String,
    version_number: String,
    included: Vec<String>,
    excluded: Vec<String>,
) -> crate::Result<PublishedLocalModpack> {
    let state = State::get().await?;
    let name = name.trim().to_string();
    let version_number = version_number.trim().to_string();
    if name.is_empty() || version_number.is_empty() {
        return Err(ErrorKind::InputError(
            "a local modpack needs a name and a version number".to_string(),
        )
        .into());
    }
    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;

    let existing = match &local_modpack_id {
        Some(id) => Some(
            storage::get_local_modpack(id, &state.pool)
                .await?
                .ok_or_else(|| {
                    ErrorKind::InputError(format!("unknown local modpack {id}"))
                })?,
        ),
        None => None,
    };
    if let Some(existing) = &existing
        && existing
            .source_instance_id
            .as_deref()
            .is_some_and(|source| source != instance_id)
    {
        return Err(ErrorKind::InputError(
            "new revisions are published from the instance the modpack came from"
                .to_string(),
        )
        .into());
    }
    let id = existing.as_ref().map_or_else(
        || uuid::Uuid::new_v4().to_string(),
        |existing| existing.id.clone(),
    );
    let revision = existing
        .as_ref()
        .map_or(1, |existing| existing.latest_revision + 1);

    let layers = list_layers(instance_id, &state.pool)
        .await?
        .into_iter()
        .map(|layer| SaikinthPackLayer {
            source_type: layer.source_type,
            name: layer.name,
            project_id: layer.modrinth_project_id,
            version_id: layer.modrinth_version_id,
            version_number: layer.version_number,
            local_modpack_id: layer.local_modpack_id,
            revision: layer.local_revision,
        })
        .collect();
    let manifest = serde_json::to_vec_pretty(&SaikinthPack {
        id: id.clone(),
        revision,
        name: name.clone(),
        layers,
    })?;

    tracing::info!(local_modpack_id = %id, revision, "publishing local modpack...");
    let (file, temporary) = state.content_store.temporary().await?;
    drop(file);
    write_instance_mrpack(
        instance_id,
        temporary.to_path_buf(),
        MrpackSelection { included, excluded },
        version_number.clone(),
        None,
        Some(name.clone()),
        MrpackExtras {
            root_files: vec![(SAIKINTH_PACK_FILE.to_string(), manifest)],
            server_required: metadata.instance.kind
                == InstanceKind::LocalServer,
        },
    )
    .await?;
    let stored = state.content_store.store_file(&temporary).await?;

    let content_set = &metadata.applied_content_set;
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    match &existing {
        Some(existing) => {
            if !storage::advance_local_modpack(
                &id,
                &name,
                existing.latest_revision,
                revision,
                &mut tx,
            )
            .await?
            {
                tx.rollback().await?;
                return Err(ErrorKind::InputError(
                    "another revision of this modpack was published meanwhile; publish again"
                        .to_string(),
                )
                .into());
            }
        }
        None => {
            storage::insert_local_modpack(&id, &name, instance_id, &mut tx)
                .await?;
        }
    }
    storage::insert_revision(
        &NewRevision {
            local_modpack_id: &id,
            revision,
            version_number: &version_number,
            blob_sha512: &stored.metadata.sha512,
            game_version: &content_set.game_version,
            loader: content_set.loader.as_str(),
            loader_version: content_set.loader_version.as_deref(),
        },
        &mut tx,
    )
    .await?;
    state
        .content_store
        .retain_in_transaction(
            &mut tx,
            REVISION_OWNER_KIND,
            &format!("{id}:{revision}"),
            &stored.metadata.sha512,
        )
        .await?;
    let outdated =
        storage::mark_layers_outdated(&id, revision, &mut tx).await?;
    tx.commit().await?;
    drop(stored);

    tracing::info!(
        local_modpack_id = %id,
        revision,
        count = outdated,
        "local modpack published."
    );
    Ok(PublishedLocalModpack { id, revision })
}

/// Every local modpack with what its latest revision targets.
#[tracing::instrument]
pub async fn list() -> crate::Result<Vec<LocalModpackSummary>> {
    let state = State::get().await?;
    Ok(storage::list_local_modpacks(&state.pool)
        .await?
        .into_iter()
        .map(|pack| LocalModpackSummary {
            id: pack.id,
            name: pack.name,
            latest_revision: pack.latest_revision,
            source_instance_id: pack.source_instance_id,
            game_version: pack.game_version,
            loader: pack.loader,
        })
        .collect())
}

/// Copies a revision's archive, the latest by default, to `export_path`
/// (decision #8: a one-off copy that nothing follows).
#[tracing::instrument]
pub async fn export_file(
    local_modpack_id: &str,
    revision: Option<i64>,
    export_path: PathBuf,
) -> crate::Result<()> {
    let state = State::get().await?;
    validate_export_destination(&export_path, &state).await?;
    let archive = revision_archive(local_modpack_id, revision, &state).await?;
    let CreatePackFile::Downloaded(file) = &archive.archive else {
        return Err(ErrorKind::InputError(
            "local modpack archive is not stored".to_string(),
        )
        .into());
    };
    tokio::fs::copy(file.path(), &export_path)
        .await
        .map_err(|error| {
            crate::util::io::IOError::with_path(error, &export_path)
        })?;
    tracing::info!(
        local_modpack_id,
        revision = archive.revision.revision,
        "local modpack exported."
    );
    Ok(())
}

/// The stored archive of a revision, the latest by default.
pub(crate) async fn revision_archive(
    local_modpack_id: &str,
    revision: Option<i64>,
    state: &State,
) -> crate::Result<RevisionArchive> {
    let pack = storage::get_local_modpack(local_modpack_id, &state.pool)
        .await?
        .ok_or_else(|| {
            ErrorKind::InputError(format!(
                "unknown local modpack {local_modpack_id}"
            ))
        })?;
    let number = revision.unwrap_or(pack.latest_revision);
    let revision = storage::get_revision(local_modpack_id, number, &state.pool)
        .await?
        .ok_or_else(|| {
            ErrorKind::InputError(format!(
                "local modpack {local_modpack_id} has no revision {number}"
            ))
        })?;
    let stored = state
        .content_store
        .lookup(Some(&revision.blob_sha512), None)
        .await?
        .ok_or_else(|| {
            ErrorKind::ContentStoreError(format!(
                "the archive of local modpack {local_modpack_id} revision {number} is missing or damaged"
            ))
        })?;
    Ok(RevisionArchive {
        pack,
        revision,
        archive: CreatePackFile::Downloaded(DownloadedFile::from_stored_file(
            stored, true,
        )),
    })
}

/// The local pack a pack archive names in its [`SAIKINTH_PACK_FILE`].
/// Only an archive byte-identical to the stored blob of the revision it
/// names is that local pack; anything else is imported as a file
/// (decision #17).
pub(crate) async fn recognize(
    manifest: Option<&str>,
    archive_sha512: &str,
    state: &State,
) -> crate::Result<Option<(SaikinthPack, LocalModpack)>> {
    let Some(manifest) = manifest else {
        return Ok(None);
    };
    let Ok(manifest) = serde_json::from_str::<SaikinthPack>(manifest) else {
        tracing::info!("unreadable saikinth-pack.json, imported as a file.");
        return Ok(None);
    };
    let Some(pack) =
        storage::get_local_modpack(&manifest.id, &state.pool).await?
    else {
        return Ok(None);
    };
    let matches =
        storage::get_revision(&pack.id, manifest.revision, &state.pool)
            .await?
            .is_some_and(|revision| {
                revision.blob_sha512.eq_ignore_ascii_case(archive_sha512)
            });
    if !matches {
        tracing::info!(
            local_modpack_id = %pack.id,
            revision = manifest.revision,
            "archive differs from the local modpack revision it names, imported as a file."
        );
        return Ok(None);
    }
    Ok(Some((manifest, pack)))
}

/// The newest revision of a local pack, `None` when the pack is gone.
pub(crate) async fn latest_revision(
    local_modpack_id: &str,
    state: &State,
) -> crate::Result<Option<i64>> {
    Ok(storage::get_local_modpack(local_modpack_id, &state.pool)
        .await?
        .map(|pack| pack.latest_revision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pack_manifest_is_camel_case_and_tolerates_missing_layers() {
        let manifest = SaikinthPack {
            id: "pack".to_string(),
            revision: 3,
            name: "Pack".to_string(),
            layers: vec![SaikinthPackLayer {
                source_type: LayerSourceType::Local,
                name: "Base".to_string(),
                project_id: None,
                version_id: None,
                version_number: Some("1".to_string()),
                local_modpack_id: Some("base".to_string()),
                revision: Some(2),
            }],
        };
        let json = serde_json::to_value(&manifest).unwrap();
        assert_eq!(json["layers"][0]["sourceType"], "local");
        assert_eq!(json["layers"][0]["localModpackId"], "base");
        assert_eq!(json["layers"][0]["versionNumber"], "1");

        let minimal: SaikinthPack = serde_json::from_str(
            r#"{"id": "pack", "revision": 1, "name": "Pack"}"#,
        )
        .unwrap();
        assert!(minimal.layers.is_empty());
        assert!(
            serde_json::from_str::<SaikinthPack>(r#"{"id": "pack"}"#).is_err()
        );
    }

    #[test]
    fn manifests_are_capped_at_64_kib() {
        assert_eq!(MAX_MANIFEST_BYTES, 64 * 1024);
        assert_eq!(SAIKINTH_PACK_FILE, "saikinth-pack.json");
    }
}
