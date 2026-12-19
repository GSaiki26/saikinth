//! Local modpacks: packs published from an instance, kept by the app as
//! numbered revisions that other instances import and follow.

mod storage;

pub(crate) use self::storage::LocalModpack;

use super::export_mrpack::{
    MrpackExtras, MrpackSelection, validate_export_destination,
    write_instance_mrpack,
};
use super::modpack_layers::{
    LayerRemoval, LayerSourceType, list_layers, remove as remove_layer,
};
use crate::ErrorKind;
use crate::State;
use crate::event::{InstancePayloadType, emit::emit_instance};
use crate::pack::install_from::CreatePackFile;
use crate::state::InstanceKind;
use crate::util::fetch::DownloadedFile;
use anyhow::Context;
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use storage::{LayerUser, LocalModpackRevision, NewRevision, RevisionListing};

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

/// The export selection a local modpack was last published with, offered
/// again on its next publish.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModpackSelection {
    pub included: Vec<String>,
    pub excluded: Vec<String>,
}

/// A revision of a local modpack with the layers applied from it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModpackRevisionSummary {
    pub revision: i64,
    pub version_number: String,
    pub created: DateTime<Utc>,
    pub game_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub used_by: Vec<LocalModpackLayerUser>,
}

/// A modpack layer applied from a local modpack revision.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModpackLayerUser {
    pub instance_id: String,
    pub instance_name: String,
    pub layer_id: String,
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
    let revision = existing.as_ref().map_or(1, |existing| {
        existing.next_revision.max(existing.latest_revision + 1)
    });
    let selection = LocalModpackSelection { included, excluded };
    let selection_json = serde_json::to_string(&selection)?;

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
        MrpackSelection {
            included: selection.included,
            excluded: selection.excluded,
        },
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
                existing.next_revision,
                revision,
                &selection_json,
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
            storage::insert_local_modpack(
                &id,
                &name,
                instance_id,
                &selection_json,
                &mut tx,
            )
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
            &revision_owner(&id, revision),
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

/// The export selection the pack was last published with, `None` when
/// none was recorded (packs published before it was kept).
#[tracing::instrument]
pub async fn last_selection(
    local_modpack_id: &str,
) -> crate::Result<Option<LocalModpackSelection>> {
    let state = State::get().await?;
    let stored = storage::get_last_selection(local_modpack_id, &state.pool)
        .await?
        .ok_or_else(|| unknown_pack(local_modpack_id))?;
    let Some(stored) = stored else {
        return Ok(None);
    };
    match serde_json::from_str(&stored) {
        Ok(selection) => Ok(Some(selection)),
        Err(error) => {
            tracing::warn!(
                error_kind = "parse_error",
                error = %error,
                "local modpack selection unreadable, ignored."
            );
            Ok(None)
        }
    }
}

/// Every revision of a local modpack, newest first, with the layers
/// applied from each.
#[tracing::instrument]
pub async fn revisions(
    local_modpack_id: &str,
) -> crate::Result<Vec<LocalModpackRevisionSummary>> {
    let state = State::get().await?;
    storage::get_local_modpack(local_modpack_id, &state.pool)
        .await?
        .ok_or_else(|| unknown_pack(local_modpack_id))?;
    let (revisions, users) = tokio::try_join!(
        storage::list_revisions(local_modpack_id, &state.pool),
        storage::list_layer_users(local_modpack_id, None, &state.pool),
    )?;
    let users = on_listed_revisions(users, &revisions);
    let mut users_by_revision: HashMap<i64, Vec<LocalModpackLayerUser>> =
        HashMap::new();
    for user in users {
        let Some(revision) = user.revision else {
            continue;
        };
        users_by_revision.entry(revision).or_default().push(
            LocalModpackLayerUser {
                instance_id: user.instance_id,
                instance_name: user.instance_name,
                layer_id: user.layer_id,
            },
        );
    }
    Ok(revisions
        .into_iter()
        .map(|revision| LocalModpackRevisionSummary {
            used_by: users_by_revision
                .remove(&revision.revision)
                .unwrap_or_default(),
            revision: revision.revision,
            version_number: revision.version_number,
            created: Utc
                .timestamp_opt(revision.created, 0)
                .single()
                .unwrap_or_else(Utc::now),
            game_version: revision.game_version,
            loader: revision.loader,
            loader_version: revision.loader_version,
        })
        .collect())
}

/// Deletes one revision, first removing every layer applied from it (files
/// included, like Remove). Deleting the newest revision makes the highest
/// remaining one the latest and updates followers; deleting the only
/// revision deletes the pack.
///
/// `confirmed_instance_ids` are the instances the user agreed to change;
/// when the instances using what is deleted differ, nothing changes and the
/// deletion fails with `local_modpack_users_changed` so they can be shown
/// again.
///
/// Every removal is planned before any runs, then the removals run one
/// after another as the usual `remove_modpack_layer` install jobs, each
/// awaited to its end, stopping at the first failure. The revision is
/// deleted only once every one succeeded. A failed job rolls its instance
/// back and leaves the revision and its archive in place, so no layer is
/// ever left reading an archive that is gone; instances cleared before it
/// are named in a `local_modpack_delete_incomplete` error.
/// Running the removals through the job engine (instead of calling the
/// removal directly) keeps its backup, rollback, progress reporting and
/// recovery after a restart.
#[tracing::instrument]
pub async fn delete_revision(
    local_modpack_id: &str,
    revision: i64,
    confirmed_instance_ids: &[String],
) -> crate::Result<()> {
    let state = State::get().await?;
    let pack = storage::get_local_modpack(local_modpack_id, &state.pool)
        .await?
        .ok_or_else(|| unknown_pack(local_modpack_id))?;
    storage::get_revision(local_modpack_id, revision, &state.pool)
        .await?
        .ok_or_else(|| unknown_revision(local_modpack_id, revision))?;
    let revisions =
        storage::list_revisions(local_modpack_id, &state.pool).await?;
    let only_revision =
        revisions.iter().all(|listed| listed.revision == revision);
    let users = on_listed_revisions(
        storage::list_layer_users(
            local_modpack_id,
            (!only_revision).then_some(revision),
            &state.pool,
        )
        .await?,
        &revisions,
    );

    tracing::info!(count = users.len(), "deleting local modpack revision...");
    ensure_confirmed(&users, confirmed_instance_ids)?;
    ensure_users_stopped(&users, &state).await?;
    plan_removals(&users, &state).await?;
    remove_layers(&users, &state).await?;

    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    if storage::count_layer_users(local_modpack_id, Some(revision), &mut tx)
        .await?
        > 0
    {
        tx.rollback().await?;
        return Err(started_using_meanwhile());
    }
    storage::delete_revision(local_modpack_id, revision, &mut tx).await?;
    state
        .content_store
        .release_in_transaction(
            &mut tx,
            REVISION_OWNER_KIND,
            &revision_owner(local_modpack_id, revision),
        )
        .await?;
    let (latest, refreshed) =
        match storage::highest_revision(local_modpack_id, &mut tx).await? {
            Some(latest) if latest < revision => {
                storage::set_latest_revision(local_modpack_id, latest, &mut tx)
                    .await?;
                let refreshed = storage::refresh_followers(
                    local_modpack_id,
                    latest,
                    &mut tx,
                )
                .await?;
                (Some(latest), refreshed)
            }
            Some(latest) => (Some(latest), Vec::new()),
            None => {
                storage::delete_local_modpack(local_modpack_id, &mut tx)
                    .await?;
                (None, Vec::new())
            }
        };
    tx.commit().await?;
    notify_edited(&refreshed).await;

    tracing::info!(
        latest_revision = latest,
        previous_latest_revision = pack.latest_revision,
        pack_deleted = latest.is_none(),
        count = refreshed.len(),
        "local modpack revision deleted."
    );
    Ok(())
}

/// Deletes a local modpack with every revision, first removing every layer
/// applied from it, the same way as [`delete_revision`].
#[tracing::instrument]
pub async fn delete(
    local_modpack_id: &str,
    confirmed_instance_ids: &[String],
) -> crate::Result<()> {
    let state = State::get().await?;
    storage::get_local_modpack(local_modpack_id, &state.pool)
        .await?
        .ok_or_else(|| unknown_pack(local_modpack_id))?;
    let users = on_listed_revisions(
        storage::list_layer_users(local_modpack_id, None, &state.pool).await?,
        &storage::list_revisions(local_modpack_id, &state.pool).await?,
    );

    tracing::info!(count = users.len(), "deleting local modpack...");
    ensure_confirmed(&users, confirmed_instance_ids)?;
    ensure_users_stopped(&users, &state).await?;
    plan_removals(&users, &state).await?;
    remove_layers(&users, &state).await?;

    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    let revisions = storage::list_revisions(local_modpack_id, &mut *tx).await?;
    let remaining = on_listed_revisions(
        storage::list_layer_users(local_modpack_id, None, &mut *tx).await?,
        &revisions,
    );
    if !remaining.is_empty() {
        tx.rollback().await?;
        return Err(started_using_meanwhile());
    }
    for revision in &revisions {
        state
            .content_store
            .release_in_transaction(
                &mut tx,
                REVISION_OWNER_KIND,
                &revision_owner(local_modpack_id, revision.revision),
            )
            .await?;
    }
    storage::delete_local_modpack(local_modpack_id, &mut tx).await?;
    tx.commit().await?;

    tracing::info!(count = revisions.len(), "local modpack deleted.");
    Ok(())
}

/// Refuses a deletion while an instance using what is deleted runs, before
/// anything changes.
async fn ensure_users_stopped(
    users: &[LayerUser],
    state: &State,
) -> crate::Result<()> {
    let instances = users
        .iter()
        .map(|user| (user.instance_id.as_str(), user.instance_name.as_str()))
        .collect::<BTreeMap<_, _>>();
    let running = futures::future::try_join_all(instances.iter().map(
        |(instance_id, name)| async move {
            Ok::<_, crate::Error>(
                crate::state::instance_has_running_process(instance_id, state)
                    .await?
                    .then_some(*name),
            )
        },
    ))
    .await?
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if running.is_empty() {
        return Ok(());
    }
    Err(ErrorKind::LocalModpackInUseRunning {
        instances: running.join(", "),
    }
    .into())
}

/// The layers in `users` on a revision in `revisions`: the users
/// [`revisions`] reports and a deletion confirms, removes and checks for.
/// A layer without a revision, or on one that is gone, reads no archive;
/// deleting the pack only detaches it (the foreign key clears its
/// `local_modpack_id`), so it is neither listed nor removed.
fn on_listed_revisions(
    users: Vec<LayerUser>,
    revisions: &[RevisionListing],
) -> Vec<LayerUser> {
    users
        .into_iter()
        .filter(|user| {
            user.revision.is_some_and(|revision| {
                revisions.iter().any(|listed| listed.revision == revision)
            })
        })
        .collect()
}

/// Refuses a deletion when the instances it changes are not the ones the
/// user confirmed, before anything changes.
fn ensure_confirmed(
    users: &[LayerUser],
    confirmed_instance_ids: &[String],
) -> crate::Result<()> {
    let actual = users
        .iter()
        .map(|user| user.instance_id.as_str())
        .collect::<BTreeSet<_>>();
    let confirmed = confirmed_instance_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if actual == confirmed {
        return Ok(());
    }
    tracing::info!(
        count = actual.len(),
        confirmed_count = confirmed.len(),
        "local modpack users changed since confirmation."
    );
    Err(ErrorKind::LocalModpackUsersChanged.into())
}

/// Plans every removal without changing anything, so a removal that cannot
/// be planned fails the deletion before any instance is touched.
async fn plan_removals(
    users: &[LayerUser],
    state: &State,
) -> crate::Result<()> {
    for user in users {
        Box::pin(LayerRemoval::plan(&user.instance_id, &user.layer_id, state))
            .await?;
    }
    Ok(())
}

/// Removes every layer in `users` (files included) through
/// `remove_modpack_layer` jobs, one after another, stopping at the first
/// failure. That job rolls its instance back; when instances were cleared
/// before it, the error names them.
async fn remove_layers(
    users: &[LayerUser],
    state: &State,
) -> crate::Result<()> {
    let mut removed: Vec<&str> = Vec::new();
    for user in users {
        if let Err(error) =
            remove_layer_and_wait(&user.instance_id, &user.layer_id, state)
                .await
        {
            tracing::warn!(
                instance_id = %user.instance_id,
                layer_id = %user.layer_id,
                removed_count = removed.len(),
                error_kind = crate::error_code(&error),
                error = %format!("{error:#}"),
                "local modpack layer removal failed."
            );
            if removed.is_empty() {
                return Err(error);
            }
            return Err(error.context(
                ErrorKind::LocalModpackDeleteIncomplete {
                    removed: removed.join(", "),
                    failed: user.instance_name.clone(),
                },
            ));
        }
        if !removed.contains(&user.instance_name.as_str()) {
            removed.push(&user.instance_name);
        }
    }
    Ok(())
}

async fn remove_layer_and_wait(
    instance_id: &str,
    layer_id: &str,
    state: &State,
) -> crate::Result<()> {
    let job = remove_layer(instance_id, layer_id, false).await?;
    let job_id = uuid::Uuid::parse_str(&job.job_id).with_context(|| {
        format!("parsing modpack layer removal job id {}", job.job_id)
    })?;
    crate::install::runner::wait_for_job(job_id, &state.pool)
        .await
        .with_context(|| format!("removing modpack layer {layer_id}"))
}

/// Sends `edited` for instances whose layers changed. The change is
/// committed already, so a failed event only delays the UI refresh.
async fn notify_edited(instance_ids: &[String]) {
    for instance_id in instance_ids {
        if let Err(error) =
            emit_instance(instance_id, InstancePayloadType::Edited).await
        {
            tracing::warn!(
                instance_id = %instance_id,
                error_kind = crate::error_code(&error),
                error = %format!("{error:#}"),
                "instance edited event failed."
            );
        }
    }
}

fn started_using_meanwhile() -> crate::Error {
    ErrorKind::LocalModpackUsersChanged.into()
}

fn unknown_pack(local_modpack_id: &str) -> crate::Error {
    ErrorKind::InputError(format!("unknown local modpack {local_modpack_id}"))
        .into()
}

fn unknown_revision(local_modpack_id: &str, revision: i64) -> crate::Error {
    ErrorKind::InputError(format!(
        "local modpack {local_modpack_id} has no revision {revision}"
    ))
    .into()
}

/// Owner of the store reference that keeps a revision's archive.
fn revision_owner(local_modpack_id: &str, revision: i64) -> String {
    format!("{local_modpack_id}:{revision}")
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
