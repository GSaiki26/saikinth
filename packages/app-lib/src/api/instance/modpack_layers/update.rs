//! Updates of followed layers: checking for newer versions or revisions,
//! planning and applying an update the user asked for (decision #6).

use super::plan::{self, InstanceState, PackRequirements, Subject};
use super::storage::{self, LayerSourceType, ModpackLayer, NewLayer};
use super::{
    ConflictChoice, LayerImport, PackLayerPlan, PackLayerSource, PlanPurpose,
    declarations, ensure_not_running, list_layers, log_undecided,
    newer_loader_version, refuse_incompatible, store_plan, stored_plan,
};
use crate::ErrorKind;
use crate::event::{InstancePayloadType, emit::emit_instance};
use crate::install::InstallJobSnapshot;
use crate::pack::install_from::CreatePackFile;
use crate::pack::install_mrpack::{PackSide, read_pack};
use crate::state::{
    CacheBehaviour, CachedEntry, InstanceMetadata, ModLoader, ReleaseChannel,
    State,
};
use futures::StreamExt;
use std::time::Duration;
use tracing::Instrument;

/// Layers checked at the same time.
const CHECK_CONCURRENCY: usize = 4;

/// Longest a single layer's check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// Checks every instance with followed layers. Failures are logged and
/// leave the layers as they are.
pub(crate) async fn check_all_updates(state: &State) {
    tracing::info!("checking modpack layer updates...");
    let instance_ids = match storage::list_followed_instances(&state.pool).await
    {
        Ok(instance_ids) => instance_ids,
        Err(error) => {
            tracing::warn!(
                error_kind = crate::error_code(&error),
                error = %format!("{error:#}"),
                "modpack layer update check failed."
            );
            return;
        }
    };
    for instance_id in &instance_ids {
        check_updates(instance_id, None, state)
            .instrument(tracing::info_span!(
                "modpack_layer_update_check",
                instance_id
            ))
            .await;
    }
    tracing::info!(
        count = instance_ids.len(),
        "modpack layer updates checked."
    );
}

/// Checks the followed layers of an instance for newer versions or
/// revisions. Failures are logged and leave the layers as they are, so
/// being offline changes nothing. Callers bind `instance_id` on their span.
pub(crate) async fn check_updates(
    instance_id: &str,
    cache_behaviour: Option<CacheBehaviour>,
    state: &State,
) {
    if let Err(error) =
        check_instance(instance_id, cache_behaviour, state).await
    {
        tracing::warn!(
            error_kind = crate::error_code(&error),
            error = %format!("{error:#}"),
            "modpack layer update check failed."
        );
    }
}

async fn check_instance(
    instance_id: &str,
    cache_behaviour: Option<CacheBehaviour>,
    state: &State,
) -> crate::Result<()> {
    let Some(metadata) =
        crate::state::get_instance(instance_id, &state.pool).await?
    else {
        return Ok(());
    };
    if metadata.content_locked {
        return Ok(());
    }
    let layers = list_layers(instance_id, &state.pool)
        .await?
        .into_iter()
        .filter(|layer| {
            layer.follow_updates && layer.source_type != LayerSourceType::File
        })
        .collect::<Vec<_>>();
    if layers.is_empty() {
        return Ok(());
    }

    let metadata = &metadata;
    let outcomes = futures::stream::iter(layers)
        .map(|layer| async move {
            let outcome = tokio::time::timeout(
                CHECK_TIMEOUT,
                latest_available(&layer, metadata, cache_behaviour, state),
            )
            .await;
            (layer, outcome)
        })
        .buffer_unordered(CHECK_CONCURRENCY)
        .collect::<Vec<_>>()
        .await;

    let mut changed = false;
    for (layer, outcome) in outcomes {
        match outcome {
            Ok(Ok(Some(latest))) => {
                changed |= storage::record_update_check(
                    &layer.id,
                    latest.as_deref(),
                    &state.pool,
                )
                .await?;
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                tracing::warn!(
                    layer_id = %layer.id,
                    error_kind = crate::error_code(&error),
                    error = %format!("{error:#}"),
                    "modpack layer update check failed."
                );
            }
            Err(_) => {
                tracing::warn!(
                    layer_id = %layer.id,
                    timeout_s = CHECK_TIMEOUT.as_secs(),
                    error_kind = "network_error",
                    "modpack layer update check failed."
                );
            }
        }
    }
    if changed {
        emit_instance(instance_id, InstancePayloadType::Edited).await?;
    }
    Ok(())
}

/// What the layer can update to: `Some(None)` when it is current, `None`
/// when that cannot be told.
async fn latest_available(
    layer: &ModpackLayer,
    metadata: &InstanceMetadata,
    cache_behaviour: Option<CacheBehaviour>,
    state: &State,
) -> crate::Result<Option<Option<String>>> {
    match layer.source_type {
        LayerSourceType::Modrinth => {
            latest_modrinth_version(layer, metadata, cache_behaviour, state)
                .await
        }
        LayerSourceType::Local => {
            let (Some(local_modpack_id), Some(revision)) =
                (&layer.local_modpack_id, layer.local_revision)
            else {
                return Ok(None);
            };
            Ok(crate::api::instance::local_modpacks::latest_revision(
                local_modpack_id,
                state,
            )
            .await?
            .map(|latest| (latest > revision).then(|| latest.to_string())))
        }
        LayerSourceType::File => Ok(None),
    }
}

/// The newest version of the layer's pack that runs on the instance and its
/// update channel allows, when it is newer than the installed one.
async fn latest_modrinth_version(
    layer: &ModpackLayer,
    metadata: &InstanceMetadata,
    cache_behaviour: Option<CacheBehaviour>,
    state: &State,
) -> crate::Result<Option<Option<String>>> {
    let (Some(project_id), Some(current_id)) =
        (&layer.modrinth_project_id, &layer.modrinth_version_id)
    else {
        return Ok(None);
    };
    let Some(versions) = CachedEntry::get_project_versions(
        project_id,
        cache_behaviour,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    else {
        return Ok(None);
    };
    let current = versions.iter().find(|version| version.id == *current_id);
    let channel = current.map_or(metadata.instance.update_channel, |current| {
        metadata.instance.update_channel.least_stable(
            ReleaseChannel::from_version_type(&current.version_type),
        )
    });
    let allowed = channel
        .version_type_fallbacks()
        .into_iter()
        .next()
        .unwrap_or_default();
    let content_set = &metadata.applied_content_set;
    let newest = versions
        .iter()
        .filter(|version| {
            allowed.contains(&version.version_type.as_str())
                && version.game_versions.iter().any(|game_version| {
                    *game_version == content_set.game_version
                })
                && pack_runs_on(content_set.loader, &version.loaders)
        })
        .max_by_key(|version| version.date_published);

    Ok(Some(
        newest
            .filter(|newest| {
                newest.id != *current_id
                    && current.is_none_or(|current| {
                        newest.date_published > current.date_published
                    })
            })
            .map(|newest| newest.id.clone()),
    ))
}

/// Whether a pack version built for `loaders` installs on an instance with
/// `loader`; Quilt instances also take Fabric packs.
fn pack_runs_on(loader: ModLoader, loaders: &[String]) -> bool {
    loaders.iter().any(|pack_loader| {
        pack_loader == "minecraft"
            || pack_loader == loader.as_str()
            || (loader == ModLoader::Quilt
                && pack_loader == ModLoader::Fabric.as_str())
    })
}

/// Plans updating a layer to `target` (a version id for Modrinth layers, a
/// revision number for local ones), by default the newest found by the
/// last check. Nothing changes until the plan is applied with [`update`].
#[tracing::instrument(skip(target))]
pub async fn plan_update(
    instance_id: &str,
    layer_id: &str,
    target: Option<String>,
) -> crate::Result<PackLayerPlan> {
    let state = State::get().await?;
    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;
    plan::ensure_layers_allowed(&metadata)?;
    ensure_not_running(instance_id, &state).await?;
    let layer = list_layers(instance_id, &state.pool)
        .await?
        .into_iter()
        .find(|layer| layer.id == layer_id)
        .ok_or_else(|| {
            ErrorKind::InputError(format!("unknown modpack layer {layer_id}"))
        })?;
    let target = target
        .or_else(|| layer.latest_available.clone())
        .ok_or_else(|| {
            ErrorKind::InputError(
                "no update is available for this modpack layer".to_string(),
            )
        })?;

    tracing::info!(update_target = %target, "reading modpack layer update...");
    let (source, file, new_layer) =
        read_target(&layer, &target, &state).await?;
    let source_sha512 = plan::archive_sha512(&file).await?;
    let mut parsed =
        read_pack(&file, PackSide::of(metadata.instance.kind)).await?;
    let declarations = parsed.declarations().await?;

    if !layer.declarations_complete {
        declarations::complete_layer_zero(
            instance_id,
            metadata.instance.kind,
            &layer,
            &state,
        )
        .await?;
    }
    let instance = InstanceState::load(instance_id, &state).await?;
    let requirements = PackRequirements::of(&parsed.pack.dependencies);
    let incompatible = requirements.incompatibility(&instance.metadata);
    let (mut diff, loader_version) = if incompatible.is_some() {
        (plan::Diff::default(), None)
    } else {
        let mut diff = plan::diff(
            &instance,
            &Subject {
                layer_id: &layer.id,
                position: layer.position,
                source_kind: plan::layer_source_kind(layer.source_type),
                before: instance.declarations(&layer.id),
                after: Some(&declarations),
                servers: plan::ServersHandling::Merge,
            },
            &state,
        )
        .await?;
        plan::conflict_titles(&mut diff.conflicts, &state).await?;
        (
            diff,
            newer_loader_version(&requirements, &instance, &state).await?,
        )
    };
    let purpose = match (&new_layer.modrinth_version_id, layer.position) {
        (Some(version_id), 0) => {
            diff.take_defaults();
            PlanPurpose::LayerZeroUpdate {
                layer_id: layer.id.clone(),
                version_id: version_id.clone(),
            }
        }
        _ => PlanPurpose::Update {
            layer_id: layer.id.clone(),
        },
    };

    let update = LayerImport {
        plan_id: uuid::Uuid::new_v4().to_string(),
        fingerprint: instance.fingerprint(),
        source,
        source_sha512,
        layer: new_layer,
        links_instance: false,
        declarations,
        diff,
        loader_version,
        incompatible,
        needs_attention: false,
    };
    let summary = update.summary();
    tracing::info!(
        plan_id = %summary.plan_id,
        add = summary.add,
        replace = summary.replace,
        remove = summary.remove,
        conflicts = summary.conflicts.len(),
        incompatible = summary.incompatible.is_some(),
        "modpack layer update planned."
    );
    store_plan(instance_id, purpose, update);
    Ok(summary)
}

/// Opens the archive a layer updates to and describes the layer after the
/// update.
async fn read_target(
    layer: &ModpackLayer,
    target: &str,
    state: &State,
) -> crate::Result<(PackLayerSource, CreatePackFile, NewLayer)> {
    let mut new_layer = NewLayer {
        id: layer.id.clone(),
        position: layer.position,
        source_type: layer.source_type,
        modrinth_project_id: layer.modrinth_project_id.clone(),
        modrinth_version_id: layer.modrinth_version_id.clone(),
        local_modpack_id: layer.local_modpack_id.clone(),
        local_revision: layer.local_revision,
        name: layer.name.clone(),
        version_number: layer.version_number.clone(),
        filename: layer.filename.clone(),
    };
    let already_current = || {
        ErrorKind::InputError(
            "this modpack layer is already at that version".to_string(),
        )
    };
    match layer.source_type {
        LayerSourceType::Modrinth => {
            let project_id =
                layer.modrinth_project_id.clone().ok_or_else(|| {
                    ErrorKind::InputError(
                        "this modpack layer has no Modrinth project"
                            .to_string(),
                    )
                })?;
            if layer.modrinth_version_id.as_deref() == Some(target) {
                return Err(already_current().into());
            }
            let (version, file) =
                declarations::fetch_modrinth_pack(target, state).await?;
            if version.project_id != project_id {
                return Err(ErrorKind::InputError(format!(
                    "version {target} does not belong to project {project_id}"
                ))
                .into());
            }
            new_layer.modrinth_version_id = Some(version.id);
            new_layer.version_number = Some(version.version_number);
            Ok((
                PackLayerSource::Modrinth {
                    project_id,
                    version_id: target.to_string(),
                },
                file,
                new_layer,
            ))
        }
        LayerSourceType::Local => {
            let local_modpack_id =
                layer.local_modpack_id.clone().ok_or_else(|| {
                    ErrorKind::InputError(
                        "the local modpack of this layer no longer exists"
                            .to_string(),
                    )
                })?;
            let revision = target.parse::<i64>().map_err(|_| {
                ErrorKind::InputError(format!(
                    "{target} is not a local modpack revision"
                ))
            })?;
            if layer.local_revision == Some(revision) {
                return Err(already_current().into());
            }
            let archive =
                crate::api::instance::local_modpacks::revision_archive(
                    &local_modpack_id,
                    Some(revision),
                    state,
                )
                .await?;
            new_layer.local_revision = Some(archive.revision.revision);
            new_layer.version_number = Some(archive.revision.version_number);
            new_layer.name = archive.pack.name;
            Ok((
                PackLayerSource::Local {
                    local_modpack_id,
                    revision: Some(revision),
                },
                archive.archive,
                new_layer,
            ))
        }
        LayerSourceType::File => Err(ErrorKind::InputError(
            "modpack layers imported from a file cannot be updated".to_string(),
        )
        .into()),
    }
}

/// Starts the install job applying a reviewed update plan. Project
/// collisions the user leaves without a choice keep their current version
/// and leave the layer needing attention (decision #16). Layer 0 updates
/// run as the instance's pack update.
#[tracing::instrument(skip(choices))]
pub async fn update(
    instance_id: &str,
    layer_id: &str,
    plan_id: &str,
    choices: Vec<ConflictChoice>,
) -> crate::Result<InstallJobSnapshot> {
    let (purpose, mut update) =
        stored_plan(instance_id, plan_id, Some(layer_id))?;
    refuse_incompatible(&update)?;
    let state = State::get().await?;
    ensure_not_running(instance_id, &state).await?;

    match purpose {
        PlanPurpose::LayerZeroUpdate { version_id, .. } => {
            super::PLANS.remove(plan_id);
            crate::api::instance::update_managed_modrinth_version(
                instance_id,
                &version_id,
            )
            .await
        }
        PlanPurpose::Update { .. } | PlanPurpose::Import => {
            let undecided = update.diff.choose_or_keep(&choices)?;
            log_undecided(&undecided);
            update.needs_attention = !undecided.is_empty();
            super::PLANS.remove(plan_id);
            crate::install::runner::update_modpack_layer(
                instance_id.to_string(),
                Box::new(update),
            )
            .await
        }
    }
}

/// Records an applied update.
pub(crate) async fn finish_update(
    instance_id: &str,
    update: &LayerImport,
    state: &State,
) -> crate::Result<()> {
    super::apply::finish_update(instance_id, update, state).await?;
    tracing::info!(
        plan_id = %update.plan_id,
        layer_id = %update.layer.id,
        needs_attention = update.needs_attention,
        "modpack layer updated."
    );
    Ok(())
}

/// Turns update checks for a layer on or off. Turning them on checks the
/// instance's followed layers right away.
#[tracing::instrument]
pub async fn set_follow(
    instance_id: &str,
    layer_id: &str,
    follow: bool,
) -> crate::Result<()> {
    let state = State::get().await?;
    let layer = list_layers(instance_id, &state.pool)
        .await?
        .into_iter()
        .find(|layer| layer.id == layer_id)
        .ok_or_else(|| {
            ErrorKind::InputError(format!("unknown modpack layer {layer_id}"))
        })?;
    if follow && layer.source_type == LayerSourceType::File {
        return Err(ErrorKind::InputError(
            "modpack layers imported from a file have no updates to follow"
                .to_string(),
        )
        .into());
    }
    storage::set_follow_updates(instance_id, layer_id, follow, &state.pool)
        .await?;
    tracing::info!(follow, "modpack layer follow setting changed.");
    if follow {
        check_updates(instance_id, None, &state).await;
    }
    emit_instance(instance_id, InstancePayloadType::Edited).await?;
    Ok(())
}
