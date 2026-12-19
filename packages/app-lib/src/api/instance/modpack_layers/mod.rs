//! Modpack layers: the modpacks applied to an instance, lowest position
//! first. Layer 0 mirrors the modpack instance link.

mod apply;
mod declarations;
mod membership;
mod plan;
mod resolve;
mod storage;
#[cfg(test)]
pub(crate) mod test_support;
mod update;

pub(crate) use self::declarations::refresh_pending_declarations;
pub(crate) use self::membership::{FileFacts, LayerMembership, LegacyRule};
pub use self::plan::{
    AutoResolved, ConflictChoice, IncompatibleReason, LayerImport,
    LayerIncompatibility, PackConflict, PackConflictOption, PackLayerPlan,
    PackLayerSource,
};
pub(crate) use self::storage::{
    DeclaredFile, DeclaredFileKind, LayerSnapshot, ModpackLayer,
    list_declared_files, list_layers, list_resolutions, restore_layers,
    snapshot_layers,
};
pub use self::storage::{LayerSourceType, LayerSyncStatus};
pub(crate) use self::update::{
    check_all_updates, check_updates, finish_update,
};
pub use self::update::{plan_update, set_follow as set_follow_updates, update};

use crate::ErrorKind;
use crate::install::{
    DisabledClientOnlyContent, InstallJobSnapshot, InstallPhaseDetails,
    InstallProgressReporter,
};
use crate::pack::install_from::{CreatePackFile, PackDependency, PackFormat};
use crate::pack::install_mrpack::{MrpackZipReader, PackSide, read_pack};
use crate::state::instances::adapters::sqlite;
use crate::state::{
    AppliedContentSetPatch, CacheBehaviour, CachedEntry, ContentItem,
    ContentSourceKind, EditInstance, InstanceLink, ProjectType, State,
};
use dashmap::DashMap;
use plan::{Diff, InstanceState, PackRequirements, Subject};
use serde::Serialize;
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use storage::{LayerSource, NewLayer};

/// One modpack applied to an instance.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackLayer {
    pub id: String,
    pub position: u32,
    pub source_type: LayerSourceType,
    pub name: String,
    pub version_number: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub local_modpack_id: Option<String>,
    pub revision: Option<i64>,
    pub follow_updates: bool,
    pub sync_status: LayerSyncStatus,
    pub latest_available: Option<String>,
    pub icon_url: Option<String>,
    /// Installed files the layer accounts for, per content type, overrides
    /// included.
    pub counts: HashMap<ProjectType, u32>,
    pub override_count: u32,
}

/// Installed files attributed to one layer.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayerContentCounts {
    pub counts: HashMap<ProjectType, u32>,
    pub overrides: u32,
}

/// Layers of an instance, lowest position first.
#[tracing::instrument]
pub async fn list(instance_id: &str) -> crate::Result<Vec<PackLayer>> {
    let state = State::get().await?;
    let instance =
        sqlite::instance_rows::get_instance_by_id(instance_id, &state.pool)
            .await?
            .ok_or_else(|| {
                ErrorKind::InputError("unknown instance".to_string())
            })?;
    let layers = list_layers(&instance.id, &state.pool).await?;
    if layers.is_empty() {
        return Ok(Vec::new());
    }
    let mut counts =
        crate::state::count_modpack_layer_content(&instance.id, &state).await?;

    let project_ids = layers
        .iter()
        .filter_map(|layer| layer.modrinth_project_id.as_deref())
        .collect::<Vec<_>>();
    let version_ids = layers
        .iter()
        .filter_map(|layer| layer.modrinth_version_id.as_deref())
        .collect::<Vec<_>>();
    let (projects, versions) = tokio::try_join!(
        async {
            if project_ids.is_empty() {
                Ok(Vec::new())
            } else {
                CachedEntry::get_project_many(
                    &project_ids,
                    None,
                    &state.pool,
                    &state.api_semaphore,
                )
                .await
            }
        },
        async {
            if version_ids.is_empty() {
                Ok(Vec::new())
            } else {
                CachedEntry::get_version_many(
                    &version_ids,
                    None,
                    &state.pool,
                    &state.api_semaphore,
                )
                .await
            }
        },
    )?;

    Ok(layers
        .into_iter()
        .map(|layer| {
            let project = layer.modrinth_project_id.as_deref().and_then(|id| {
                projects.iter().find(|project| project.id == id)
            });
            let version = layer.modrinth_version_id.as_deref().and_then(|id| {
                versions.iter().find(|version| version.id == id)
            });
            let counts = counts.remove(&layer.id).unwrap_or_default();
            let name = match (layer.source_type, project) {
                (LayerSourceType::Modrinth, Some(project)) => {
                    project.title.clone()
                }
                (
                    LayerSourceType::Modrinth
                    | LayerSourceType::Local
                    | LayerSourceType::File,
                    _,
                ) => layer.name,
            };

            PackLayer {
                id: layer.id,
                position: layer.position,
                source_type: layer.source_type,
                name,
                version_number: layer.version_number.or_else(|| {
                    version.map(|version| version.version_number.clone())
                }),
                project_id: layer.modrinth_project_id,
                version_id: layer.modrinth_version_id,
                local_modpack_id: layer.local_modpack_id,
                revision: layer.local_revision,
                follow_updates: layer.follow_updates,
                sync_status: layer.sync_status,
                latest_available: layer.latest_available,
                icon_url: project.and_then(|project| project.icon_url.clone()),
                counts: counts.counts,
                override_count: counts.overrides,
            }
        })
        .collect())
}

/// Installed files a layer accounts for, each with its provenance.
#[tracing::instrument]
pub async fn content(
    instance_id: &str,
    layer_id: &str,
    cache_behaviour: Option<CacheBehaviour>,
) -> crate::Result<Vec<ContentItem>> {
    let state = State::get().await?;
    crate::state::list_modpack_layer_content(
        instance_id,
        layer_id,
        cache_behaviour,
        &state,
    )
    .await
}

/// Keeps layer 0 in step with a modpack instance link. Runs in the
/// transaction that writes the link.
pub(crate) async fn mirror_link_to_layer_zero(
    instance_id: &str,
    link: &InstanceLink,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    match layer_source_of_link(link) {
        Some(source) => {
            storage::upsert_layer_zero(instance_id, &source, tx).await
        }
        None => storage::delete_layer_zero(instance_id, tx).await,
    }
}

fn layer_source_of_link(link: &InstanceLink) -> Option<LayerSource> {
    match link {
        InstanceLink::ModrinthModpack {
            project_id,
            version_id,
        } => Some(LayerSource {
            source_type: LayerSourceType::Modrinth,
            modrinth_project_id: Some(project_id.clone()),
            modrinth_version_id: Some(version_id.clone()),
            name: None,
            version_number: None,
            filename: None,
        }),
        InstanceLink::ImportedModpack {
            project_id,
            version_id,
            name,
            version_number,
            filename,
        } => Some(LayerSource {
            source_type: LayerSourceType::File,
            modrinth_project_id: project_id.clone(),
            modrinth_version_id: version_id.clone(),
            name: name.clone(),
            version_number: version_number.clone(),
            filename: filename.clone(),
        }),
        InstanceLink::Unmanaged
        | InstanceLink::ServerProject { .. }
        | InstanceLink::ServerProjectModpack { .. }
        | InstanceLink::ModrinthHosting { .. }
        | InstanceLink::SharedInstance { .. } => None,
    }
}

/// How long a reviewed import plan can be applied.
const PLAN_TTL: Duration = Duration::from_secs(15 * 60);

/// Import plans waiting for the user's choices, by plan id.
static PLANS: LazyLock<DashMap<String, StoredPlan>> =
    LazyLock::new(DashMap::new);

struct StoredPlan {
    instance_id: String,
    created: Instant,
    purpose: PlanPurpose,
    import: LayerImport,
}

/// What a stored plan is applied by.
#[derive(Clone, Debug, Eq, PartialEq)]
enum PlanPurpose {
    Import,
    /// An update of a layer above position 0, applied by the layer engine.
    Update {
        layer_id: String,
    },
    /// An update of layer 0, applied by the instance's pack update.
    LayerZeroUpdate {
        layer_id: String,
        version_id: String,
    },
}

impl PlanPurpose {
    fn layer_id(&self) -> Option<&str> {
        match self {
            Self::Import => None,
            Self::Update { layer_id }
            | Self::LayerZeroUpdate { layer_id, .. } => Some(layer_id),
        }
    }
}

/// Stores a plan for [`PLAN_TTL`], dropping expired ones.
fn store_plan(instance_id: &str, purpose: PlanPurpose, import: LayerImport) {
    PLANS.retain(|_, plan| plan.created.elapsed() < PLAN_TTL);
    PLANS.insert(
        import.plan_id.clone(),
        StoredPlan {
            instance_id: instance_id.to_string(),
            created: Instant::now(),
            purpose,
            import,
        },
    );
}

/// A stored plan for the instance and layer, or `modpack_plan_expired`.
fn stored_plan(
    instance_id: &str,
    plan_id: &str,
    layer_id: Option<&str>,
) -> crate::Result<(PlanPurpose, LayerImport)> {
    let plan = PLANS
        .get(plan_id)
        .filter(|plan| {
            plan.instance_id == instance_id
                && plan.purpose.layer_id() == layer_id
                && plan.created.elapsed() < PLAN_TTL
        })
        .ok_or(ErrorKind::ModpackPlanExpired)?;
    Ok((plan.purpose.clone(), plan.import.clone()))
}

/// Refuses applying a plan whose pack cannot join the instance.
fn refuse_incompatible(import: &LayerImport) -> crate::Result<()> {
    let Some(incompatible) = &import.incompatible else {
        return Ok(());
    };
    Err(ErrorKind::ModpackLayerIncompatible {
        reason: match incompatible.reason {
            IncompatibleReason::GameVersion => "game_version",
            IncompatibleReason::Loader => "loader",
        }
        .to_string(),
        expected: incompatible.expected.clone(),
        found: incompatible.found.clone(),
    }
    .into())
}

/// Refuses changing the files of a running instance (decision #7), with
/// the error the install job would give.
async fn ensure_not_running(
    instance_id: &str,
    state: &State,
) -> crate::Result<()> {
    if crate::state::instance_has_running_process(instance_id, state).await? {
        return Err(ErrorKind::InstanceRunning {
            action: "installing or updating its content",
        }
        .into());
    }
    Ok(())
}

/// Plans importing a modpack as a new layer of the instance, without
/// changing anything. The plan can be applied with [`import`] for
/// [`PLAN_TTL`].
#[tracing::instrument(skip(source))]
pub async fn plan_import(
    instance_id: &str,
    source: PackLayerSource,
) -> crate::Result<PackLayerPlan> {
    let state = State::get().await?;
    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;
    plan::ensure_layers_allowed(&metadata)?;
    let layers = list_layers(instance_id, &state.pool).await?;
    let side = PackSide::of(metadata.instance.kind);

    tracing::info!("reading modpack layer source...");
    let (file, mut layer) =
        read_source(instance_id, &source, &layers, &state).await?;
    let source_sha512 = plan::archive_sha512(&file).await?;
    let mut parsed = read_pack(&file, side).await?;
    if matches!(source, PackLayerSource::File { .. }) {
        recognize_local_pack(
            instance_id,
            &mut parsed,
            &source_sha512,
            &mut layer,
            &layers,
            &state,
        )
        .await?;
    }
    let declarations = parsed.declarations().await?;
    if layer.name.is_empty() {
        layer.name.clone_from(&parsed.pack.name);
    }
    if layer.version_number.is_none() {
        layer.version_number = Some(parsed.pack.version_id.clone());
    }

    if let Some(layer_zero) = layers.iter().find(|layer| layer.position == 0) {
        declarations::complete_layer_zero(
            instance_id,
            metadata.instance.kind,
            layer_zero,
            &state,
        )
        .await?;
    }
    let instance = InstanceState::load(instance_id, &state).await?;
    let links_instance = instance.layers.is_empty()
        && matches!(instance.metadata.link, InstanceLink::Unmanaged)
        && layer.source_type != LayerSourceType::Local;
    layer.position = if links_instance {
        0
    } else {
        instance
            .layers
            .iter()
            .map(|layer| layer.position + 1)
            .max()
            .unwrap_or(1)
    };

    let requirements = PackRequirements::of(&parsed.pack.dependencies);
    let incompatible = requirements.incompatibility(&instance.metadata);
    let (diff, loader_version) = if incompatible.is_some() {
        (Diff::default(), None)
    } else {
        let mut diff = plan::diff(
            &instance,
            &Subject {
                layer_id: &layer.id,
                position: layer.position,
                source_kind: plan::layer_source_kind(layer.source_type),
                before: &[],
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

    let import = LayerImport {
        plan_id: uuid::Uuid::new_v4().to_string(),
        fingerprint: instance.fingerprint(),
        source,
        source_sha512,
        layer,
        links_instance,
        declarations,
        diff,
        loader_version,
        incompatible,
        needs_attention: false,
    };
    let summary = import.summary();
    tracing::info!(
        plan_id = %summary.plan_id,
        add = summary.add,
        replace = summary.replace,
        remove = summary.remove,
        conflicts = summary.conflicts.len(),
        incompatible = summary.incompatible.is_some(),
        "modpack layer import planned."
    );
    store_plan(instance_id, PlanPurpose::Import, import);
    Ok(summary)
}

/// Starts the install job applying a reviewed import plan with the user's
/// conflict choices.
#[tracing::instrument(skip(choices))]
pub async fn import(
    instance_id: &str,
    plan_id: &str,
    choices: Vec<ConflictChoice>,
) -> crate::Result<InstallJobSnapshot> {
    let (_, mut import) = stored_plan(instance_id, plan_id, None)?;
    refuse_incompatible(&import)?;
    import.diff.choose(&choices)?;
    PLANS.remove(plan_id);

    crate::install::runner::import_modpack_layer(
        instance_id.to_string(),
        Box::new(import),
    )
    .await
}

/// Starts the install job removing a layer. `keep_files` detaches it,
/// keeping its files as local content; otherwise files no other layer
/// declares are deleted unless they were edited (decision #3).
#[tracing::instrument]
pub async fn remove(
    instance_id: &str,
    layer_id: &str,
    keep_files: bool,
) -> crate::Result<InstallJobSnapshot> {
    let state = State::get().await?;
    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;
    plan::ensure_layers_allowed(&metadata)?;
    if !list_layers(instance_id, &state.pool)
        .await?
        .iter()
        .any(|layer| layer.id == layer_id)
    {
        return Err(ErrorKind::InputError(format!(
            "unknown modpack layer {layer_id}"
        ))
        .into());
    }

    crate::install::runner::remove_modpack_layer(
        instance_id.to_string(),
        layer_id.to_string(),
        keep_files,
    )
    .await
}

/// Opens the archive of an import source and describes the layer it
/// becomes.
async fn read_source(
    instance_id: &str,
    source: &PackLayerSource,
    layers: &[ModpackLayer],
    state: &State,
) -> crate::Result<(CreatePackFile, NewLayer)> {
    match source {
        PackLayerSource::Modrinth {
            project_id,
            version_id,
        } => {
            if layers.iter().any(|layer| {
                layer.modrinth_project_id.as_deref() == Some(project_id)
            }) {
                return Err(ErrorKind::InputError(
                    "this modpack is already applied to the instance"
                        .to_string(),
                )
                .into());
            }
            let (version, file) =
                declarations::fetch_modrinth_pack(version_id, state).await?;
            if version.project_id != *project_id {
                return Err(ErrorKind::InputError(format!(
                    "version {version_id} does not belong to project {project_id}"
                ))
                .into());
            }
            let name = CachedEntry::get_project(
                project_id,
                None,
                &state.pool,
                &state.api_semaphore,
            )
            .await?
            .map(|project| project.title)
            .unwrap_or_default();
            Ok((
                file,
                NewLayer {
                    id: NewLayer::generate_id(),
                    position: 0,
                    source_type: LayerSourceType::Modrinth,
                    modrinth_project_id: Some(project_id.clone()),
                    modrinth_version_id: Some(version_id.clone()),
                    local_modpack_id: None,
                    local_revision: None,
                    name,
                    version_number: Some(version.version_number),
                    filename: None,
                },
            ))
        }
        PackLayerSource::Local {
            local_modpack_id,
            revision,
        } => {
            let archive =
                crate::api::instance::local_modpacks::revision_archive(
                    local_modpack_id,
                    *revision,
                    state,
                )
                .await?;
            ensure_local_importable(instance_id, &archive.pack, layers)?;
            Ok((
                archive.archive,
                NewLayer {
                    id: NewLayer::generate_id(),
                    position: 0,
                    source_type: LayerSourceType::Local,
                    modrinth_project_id: None,
                    modrinth_version_id: None,
                    local_modpack_id: Some(archive.pack.id),
                    local_revision: Some(archive.revision.revision),
                    name: archive.pack.name,
                    version_number: Some(archive.revision.version_number),
                    filename: None,
                },
            ))
        }
        PackLayerSource::File { path } => Ok((
            CreatePackFile::Path(path.clone()),
            NewLayer {
                id: NewLayer::generate_id(),
                position: 0,
                source_type: LayerSourceType::File,
                modrinth_project_id: None,
                modrinth_version_id: None,
                local_modpack_id: None,
                local_revision: None,
                name: String::new(),
                version_number: None,
                filename: path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string()),
            },
        )),
    }
}

/// Refuses importing a local pack into the instance it was published from
/// (`modpack_layer_self_import`) or into one that already has it.
fn ensure_local_importable(
    instance_id: &str,
    pack: &crate::api::instance::local_modpacks::LocalModpack,
    layers: &[ModpackLayer],
) -> crate::Result<()> {
    if pack.source_instance_id.as_deref() == Some(instance_id) {
        return Err(ErrorKind::ModpackLayerSelfImport.into());
    }
    if layers
        .iter()
        .any(|layer| layer.local_modpack_id.as_deref() == Some(&pack.id))
    {
        return Err(ErrorKind::InputError(
            "this modpack is already applied to the instance".to_string(),
        )
        .into());
    }
    Ok(())
}

/// Makes a file import of a published local pack a followable `local`
/// layer when its archive names a pack this app knows (decision #17).
async fn recognize_local_pack(
    instance_id: &str,
    parsed: &mut crate::pack::install_mrpack::ParsedPack,
    archive_sha512: &str,
    layer: &mut NewLayer,
    layers: &[ModpackLayer],
    state: &State,
) -> crate::Result<()> {
    let manifest = match parsed.reader.entries().iter().position(|entry| {
        entry.name == crate::api::instance::local_modpacks::SAIKINTH_PACK_FILE
    }) {
        Some(index) => {
            let manifest = parsed
                .reader
                .read_bounded_entry_to_string(
                    index,
                    crate::api::instance::local_modpacks::MAX_MANIFEST_BYTES,
                )
                .await?;
            if manifest.is_none() {
                tracing::info!(
                    max_bytes = crate::api::instance::local_modpacks::MAX_MANIFEST_BYTES,
                    "saikinth-pack.json too large or not UTF-8, imported as a file."
                );
            }
            manifest
        }
        None => None,
    };
    let Some((manifest, pack)) =
        crate::api::instance::local_modpacks::recognize(
            manifest.as_deref(),
            archive_sha512,
            state,
        )
        .await?
    else {
        return Ok(());
    };
    ensure_local_importable(instance_id, &pack, layers)?;
    tracing::info!(
        local_modpack_id = %pack.id,
        revision = manifest.revision,
        "modpack file recognised as a local modpack."
    );
    layer.source_type = LayerSourceType::Local;
    layer.local_modpack_id = Some(pack.id);
    layer.local_revision = Some(manifest.revision);
    layer.name = pack.name;
    Ok(())
}

/// The pack's loader version, resolved the way installing a pack resolves
/// it, when it is newer than the instance's.
async fn newer_loader_version(
    requirements: &PackRequirements,
    instance: &InstanceState,
    state: &State,
) -> crate::Result<Option<String>> {
    let content_set = &instance.metadata.applied_content_set;
    if requirements.loader != content_set.loader
        || requirements.loader_version.is_none()
    {
        return Ok(None);
    }
    let resolved = crate::launcher::get_loader_version_from_profile(
        &content_set.game_version,
        requirements.loader,
        requirements.loader_version.as_deref(),
        &state.directories,
    )
    .await?
    .map(|version| version.id);
    Ok(PackRequirements {
        game_version: None,
        loader: requirements.loader,
        loader_version: resolved,
    }
    .newer_loader_version(&instance.metadata))
}

/// Checks a queued import still matches the instance it was planned for.
pub(crate) async fn verify_import(
    instance_id: &str,
    import: &LayerImport,
    state: &State,
) -> crate::Result<()> {
    let instance = InstanceState::load(instance_id, state).await?;
    plan::ensure_layers_allowed(&instance.metadata)?;
    if instance.fingerprint() != import.fingerprint {
        tracing::info!(
            plan_id = %import.plan_id,
            "modpack layers changed since the import was planned."
        );
        return Err(ErrorKind::ModpackPlanExpired.into());
    }
    Ok(())
}

/// Applies an import's file changes and the loader version it needs. The
/// layer is recorded by [`finish_import`] once the instance is installed.
pub(crate) async fn apply_import(
    instance_id: &str,
    import: &LayerImport,
    reporter: &InstallProgressReporter,
    state: &State,
) -> crate::Result<Vec<DisabledClientOnlyContent>> {
    let metadata = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| ErrorKind::InputError("unknown instance".to_string()))?;
    let file = match &import.source {
        PackLayerSource::Modrinth { version_id, .. } => {
            declarations::fetch_modrinth_pack(version_id, state)
                .await?
                .1
        }
        PackLayerSource::File { path } => CreatePackFile::Path(path.clone()),
        PackLayerSource::Local {
            local_modpack_id, ..
        } => {
            crate::api::instance::local_modpacks::revision_archive(
                local_modpack_id,
                import.layer.local_revision,
                state,
            )
            .await?
            .archive
        }
    };
    if plan::archive_sha512(&file).await? != import.source_sha512 {
        tracing::info!(
            plan_id = %import.plan_id,
            "modpack archive changed since the import was planned."
        );
        return Err(ErrorKind::ModpackPlanExpired.into());
    }
    let mut parsed =
        read_pack(&file, PackSide::of(metadata.instance.kind)).await?;
    let details = InstallPhaseDetails::Modpack {
        project_id: import.layer.modrinth_project_id.clone(),
        version_id: import.layer.modrinth_version_id.clone(),
        title: Some(import.layer.name.clone()),
    };
    let disabled = apply::apply_actions(
        instance_id,
        &import.diff.actions,
        Some(apply::SubjectArchive {
            reader: &mut parsed.reader,
            pack: &parsed.pack,
        }),
        (import.layer.position > 0).then_some(import.layer.id.as_str()),
        import.layer.modrinth_version_id.as_deref(),
        reporter,
        &details,
        state,
    )
    .await?;
    if let Some(loader_version) = &import.loader_version {
        crate::state::edit_instance(
            instance_id,
            EditInstance {
                content_set_patch: Some(AppliedContentSetPatch {
                    loader_version: Some(Some(loader_version.clone())),
                    ..Default::default()
                }),
                ..Default::default()
            },
            state,
        )
        .await?;
    }
    Ok(disabled)
}

/// Records an applied import: the layer, its declarations and resolutions.
pub(crate) async fn finish_import(
    instance_id: &str,
    import: &LayerImport,
    state: &State,
) -> crate::Result<()> {
    apply::finish_import(instance_id, import, state).await?;
    tracing::info!(
        plan_id = %import.plan_id,
        layer_id = %import.layer.id,
        position = import.layer.position,
        "modpack layer imported."
    );
    Ok(())
}

/// A planned layer removal.
pub(crate) struct LayerRemoval {
    layer: ModpackLayer,
    content_set_id: String,
    /// Paths the layer declares and no other layer does.
    released_paths: Vec<String>,
    /// Remaining layers with a collision that kept its current version.
    attention_layers: Vec<String>,
    diff: Diff,
}

impl LayerRemoval {
    /// Instance-relative paths the layer declares.
    pub(crate) async fn declared_paths(
        instance_id: &str,
        layer_id: &str,
        pool: &SqlitePool,
    ) -> crate::Result<Vec<String>> {
        Ok(list_declared_files(instance_id, pool)
            .await?
            .into_iter()
            .filter(|(id, _)| id == layer_id)
            .map(|(_, file)| file.relative_path)
            .collect())
    }

    /// Plans removing a layer: files only it declares go, files another
    /// layer declares switch to that layer's version.
    pub(crate) async fn plan(
        instance_id: &str,
        layer_id: &str,
        state: &State,
    ) -> crate::Result<Self> {
        let mut instance = InstanceState::load(instance_id, state).await?;
        plan::ensure_layers_allowed(&instance.metadata)?;
        let layer = instance.layer(layer_id).cloned().ok_or_else(|| {
            ErrorKind::InputError(format!("unknown modpack layer {layer_id}"))
        })?;
        if !layer.declarations_complete {
            declarations::complete_layer_zero(
                instance_id,
                instance.metadata.instance.kind,
                &layer,
                state,
            )
            .await?;
            instance = InstanceState::load(instance_id, state).await?;
        }
        let mut diff = plan::diff(
            &instance,
            &Subject {
                layer_id: &layer.id,
                position: layer.position,
                source_kind: plan::layer_source_kind(layer.source_type),
                before: instance.declarations(&layer.id),
                after: None,
                servers: plan::ServersHandling::Merge,
            },
            state,
        )
        .await?;
        let undecided = diff.take_defaults();
        log_undecided(&undecided);
        let mut attention_layers = undecided
            .iter()
            .flat_map(|conflict| &conflict.options)
            .map(|option| option.layer_id.clone())
            .filter(|id| *id != layer.id)
            .collect::<Vec<_>>();
        attention_layers.sort_unstable();
        attention_layers.dedup();
        let others = instance
            .layers
            .iter()
            .filter(|other| other.id != layer.id)
            .flat_map(|other| instance.declarations(&other.id))
            .map(|file| file.relative_path.as_str())
            .collect::<std::collections::HashSet<_>>();
        let released_paths = instance
            .declarations(&layer.id)
            .iter()
            .filter(|file| !others.contains(file.relative_path.as_str()))
            .map(|file| file.relative_path.clone())
            .collect();
        Ok(Self {
            content_set_id: instance.metadata.applied_content_set.id.clone(),
            released_paths,
            attention_layers,
            layer,
            diff,
        })
    }

    /// Deletes the layer's files unless `keep_files`, then the layer.
    pub(crate) async fn apply(
        mut self,
        instance_id: &str,
        keep_files: bool,
        reporter: &InstallProgressReporter,
        state: &State,
    ) -> crate::Result<Vec<DisabledClientOnlyContent>> {
        let disabled = if keep_files {
            self.diff = Diff {
                cleared_resolutions: std::mem::take(
                    &mut self.diff.cleared_resolutions,
                ),
                ..Diff::default()
            };
            Vec::new()
        } else {
            apply::apply_actions(
                instance_id,
                &self.diff.actions,
                None,
                (self.layer.position > 0).then_some(self.layer.id.as_str()),
                None,
                reporter,
                &InstallPhaseDetails::Modpack {
                    project_id: self.layer.modrinth_project_id.clone(),
                    version_id: self.layer.modrinth_version_id.clone(),
                    title: Some(self.layer.name.clone()),
                },
                state,
            )
            .await?
        };
        apply::finish_remove(
            instance_id,
            &self.content_set_id,
            &self.layer,
            &self.released_paths,
            &self.attention_layers,
            &self.diff,
            state,
        )
        .await?;
        tracing::info!(
            layer_id = %self.layer.id,
            keep_files,
            "modpack layer removed."
        );
        Ok(disabled)
    }
}

/// Logs project collisions no version could be picked for; they keep their
/// current version and flag their layers (decision #16).
fn log_undecided(undecided: &[plan::PlannedConflict]) {
    for conflict in undecided {
        tracing::warn!(
            project_id = ?conflict.project_id,
            path = %conflict.path,
            error_kind = "modpack_layer_conflict_unresolved",
            "modpack layer collision kept its current version."
        );
    }
}

/// Records the declarations of layer 0 read while its pack was installed.
pub(crate) async fn record_layer_zero_declarations(
    instance_id: &str,
    declarations: &[DeclaredFile],
    pool: &SqlitePool,
) -> crate::Result<()> {
    storage::record_layer_zero_declarations(instance_id, declarations, pool)
        .await?;
    Ok(())
}

/// Releases the stored archives of file layers that no longer exist, before
/// the content store collects unreferenced blobs. A failure is retried on
/// the next pass.
pub(crate) async fn release_orphaned_archives(state: &State) {
    match storage::release_orphaned_archives(&state.pool).await {
        Ok(0) => {}
        Ok(count) => {
            tracing::info!(count, "orphaned modpack layer archives released.");
        }
        Err(error) => tracing::warn!(
            error_kind = crate::error_code(&error),
            error = %format!("{error:#}"),
            "modpack layer archive release failed."
        ),
    }
}

/// Paths the instance's layers above position 0 declare. Installing or
/// updating the instance's own pack outside the layer engine (a shared
/// instance) leaves them to those layers; layer 0 is that pack itself.
pub(crate) async fn upper_layer_paths(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<std::collections::HashSet<String>> {
    let (layers, declared) = tokio::try_join!(
        list_layers(instance_id, pool),
        list_declared_files(instance_id, pool),
    )?;
    let upper_layers = layers
        .into_iter()
        .filter(|layer| layer.position > 0)
        .map(|layer| layer.id)
        .collect::<std::collections::HashSet<_>>();
    Ok(declared
        .into_iter()
        .filter(|(layer_id, _)| upper_layers.contains(layer_id))
        .map(|(_, file)| file.relative_path)
        .collect())
}

/// Whether installing a pack into the instance has to leave other layers'
/// files alone: layers above position 0 exist and the instance link is a
/// modpack link or none.
pub(crate) async fn uses_layer_engine(
    instance_id: &str,
    pool: &SqlitePool,
) -> crate::Result<bool> {
    if !list_layers(instance_id, pool)
        .await?
        .iter()
        .any(|layer| layer.position > 0)
    {
        return Ok(false);
    }
    let link =
        sqlite::instance_rows::get_instance_link(instance_id, pool).await?;
    Ok(match link {
        InstanceLink::Unmanaged
        | InstanceLink::ModrinthModpack { .. }
        | InstanceLink::ImportedModpack { .. } => true,
        InstanceLink::ServerProject { .. }
        | InstanceLink::ServerProjectModpack { .. }
        | InstanceLink::ModrinthHosting { .. }
        | InstanceLink::SharedInstance { .. } => false,
    })
}

/// Installing a new pack version as layer 0 of an instance with more
/// layers: a diff against the other layers instead of a full reinstall.
pub(crate) struct LayerZeroUpdate {
    diff: Diff,
    needs_attention: bool,
    previous_loader_version: Option<String>,
}

/// Plans installing a pack as layer 0, or `None` when the instance has no
/// other layers and the pack replaces its content wholesale. Layer 0's
/// `servers.dat` is merged into the modpack servers alongside the other
/// layers' servers (decision #1); without `merge_servers` the pack's
/// `servers.dat` files are left out entirely.
pub(crate) async fn plan_layer_zero_update(
    instance_id: &str,
    declarations: &[DeclaredFile],
    dependencies: &HashMap<PackDependency, String>,
    source_kind: ContentSourceKind,
    merge_servers: bool,
    state: &State,
) -> crate::Result<Option<LayerZeroUpdate>> {
    if !uses_layer_engine(instance_id, &state.pool).await? {
        return Ok(None);
    }
    let mut instance = InstanceState::load(instance_id, state).await?;
    let content_set = &instance.metadata.applied_content_set;
    let requirements = PackRequirements::of(dependencies);
    if requirements.game_version.as_deref() != Some(&content_set.game_version) {
        return Err(ErrorKind::ModpackLayerIncompatible {
            reason: "game_version".to_string(),
            expected: content_set.game_version.clone(),
            found: requirements.game_version.unwrap_or_default(),
        }
        .into());
    }
    if requirements.loader != content_set.loader {
        return Err(ErrorKind::ModpackLayerIncompatible {
            reason: "loader".to_string(),
            expected: content_set.loader.as_str().to_string(),
            found: requirements.loader.as_str().to_string(),
        }
        .into());
    }
    if let Some(layer_zero) = instance
        .layers
        .iter()
        .find(|layer| layer.position == 0 && !layer.declarations_complete)
        .cloned()
    {
        declarations::complete_layer_zero(
            instance_id,
            instance.metadata.instance.kind,
            &layer_zero,
            state,
        )
        .await?;
        instance = InstanceState::load(instance_id, state).await?;
    }
    let layer_zero_id = instance
        .layers
        .iter()
        .find(|layer| layer.position == 0)
        .map_or_else(
            || "modpack-layer:pending".to_string(),
            |layer| layer.id.clone(),
        );
    let mut diff = plan::diff(
        &instance,
        &Subject {
            layer_id: &layer_zero_id,
            position: 0,
            source_kind,
            before: instance.declarations(&layer_zero_id),
            after: Some(declarations),
            servers: if merge_servers {
                plan::ServersHandling::Merge
            } else {
                plan::ServersHandling::Ignore
            },
        },
        state,
    )
    .await?;
    let undecided = diff.take_defaults();
    log_undecided(&undecided);
    let needs_attention = !undecided.is_empty();
    tracing::info!(
        actions = diff.actions.len(),
        needs_attention,
        "modpack layer 0 update planned."
    );
    Ok(Some(LayerZeroUpdate {
        diff,
        needs_attention,
        previous_loader_version: instance
            .metadata
            .applied_content_set
            .loader_version
            .clone(),
    }))
}

impl LayerZeroUpdate {
    /// Restores the instance's loader version when the pack asked for an
    /// older one, so the highest wins (decision #4).
    pub(crate) async fn keep_highest_loader_version(
        &self,
        instance_id: &str,
        state: &State,
    ) -> crate::Result<()> {
        let Some(previous) = &self.previous_loader_version else {
            return Ok(());
        };
        let current = crate::state::get_instance(instance_id, &state.pool)
            .await?
            .and_then(|metadata| metadata.applied_content_set.loader_version);
        let older = current.as_deref().is_none_or(|current| {
            resolve::compare_loader_versions(previous, current)
                == std::cmp::Ordering::Greater
        });
        if older {
            crate::state::edit_instance(
                instance_id,
                EditInstance {
                    content_set_patch: Some(AppliedContentSetPatch {
                        loader_version: Some(Some(previous.clone())),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                state,
            )
            .await?;
        }
        Ok(())
    }

    /// Records the update's resolutions once the pack is installed.
    pub(crate) async fn finish(
        &self,
        instance_id: &str,
        state: &State,
    ) -> crate::Result<()> {
        apply::finish_layer_zero_update(
            instance_id,
            &self.diff,
            self.needs_attention,
            state,
        )
        .await
    }
}

/// Applies a layer 0 update from the pack archive being installed.
#[expect(clippy::too_many_arguments)]
pub(crate) async fn apply_layer_zero_update(
    instance_id: &str,
    update: &LayerZeroUpdate,
    reader: &mut MrpackZipReader,
    pack: &PackFormat,
    version_id: Option<&str>,
    reporter: &InstallProgressReporter,
    details: &InstallPhaseDetails,
    state: &State,
) -> crate::Result<Vec<DisabledClientOnlyContent>> {
    apply::apply_actions(
        instance_id,
        &update.diff.actions,
        Some(apply::SubjectArchive { reader, pack }),
        None,
        version_id,
        reporter,
        details,
        state,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::test_support::{
        content_set_id, insert_file, insert_instance, layer, memory_pool,
        modrinth_link,
    };
    use crate::state::InstanceKind;
    use std::io::Write;

    const INSTANCE: &str = "local:layers";

    fn imported_link() -> InstanceLink {
        InstanceLink::ImportedModpack {
            project_id: None,
            version_id: None,
            name: Some("Imported".to_string()),
            version_number: Some("2.0".to_string()),
            filename: Some("pack.mrpack".to_string()),
        }
    }

    fn new_layer(
        id: &str,
        position: u32,
        source_type: LayerSourceType,
    ) -> NewLayer {
        NewLayer {
            id: id.to_string(),
            position,
            source_type,
            modrinth_project_id: None,
            modrinth_version_id: None,
            local_modpack_id: None,
            local_revision: None,
            name: "Layer".to_string(),
            version_number: None,
            filename: Some("pack.mrpack".to_string()),
        }
    }

    async fn add_upper_layer(pool: &SqlitePool, instance_id: &str) {
        let mut tx = pool.begin().await.unwrap();
        storage::insert_layer(
            instance_id,
            &new_layer(
                &format!("modpack-layer:upper-{instance_id}"),
                1,
                LayerSourceType::File,
            ),
            &[],
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn write_link(pool: &SqlitePool, link: &InstanceLink, commit: bool) {
        let mut tx = pool.begin().await.unwrap();
        sqlite::instance_rows::upsert_instance_link(INSTANCE, link, &mut tx)
            .await
            .unwrap();
        if commit {
            tx.commit().await.unwrap();
        } else {
            tx.rollback().await.unwrap();
        }
    }

    #[tokio::test]
    async fn layer_zero_mirrors_the_instance_link() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &InstanceLink::Unmanaged,
        )
        .await;
        assert!(list_layers(INSTANCE, &pool).await.unwrap().is_empty());

        write_link(&pool, &modrinth_link("v1"), true).await;
        let layers = list_layers(INSTANCE, &pool).await.unwrap();
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].position, 0);
        assert_eq!(layers[0].source_type, LayerSourceType::Modrinth);
        assert_eq!(layers[0].modrinth_project_id.as_deref(), Some("pack"));
        assert_eq!(layers[0].modrinth_version_id.as_deref(), Some("v1"));

        write_link(&pool, &imported_link(), true).await;
        let layers = list_layers(INSTANCE, &pool).await.unwrap();
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].source_type, LayerSourceType::File);
        assert_eq!(layers[0].name, "Imported");
        assert_eq!(layers[0].version_number.as_deref(), Some("2.0"));
        assert_eq!(layers[0].filename.as_deref(), Some("pack.mrpack"));

        write_link(
            &pool,
            &InstanceLink::ServerProject {
                project_id: "server".to_string(),
            },
            true,
        )
        .await;
        assert!(list_layers(INSTANCE, &pool).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn layer_zero_changes_with_the_link_transaction() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        write_link(&pool, &modrinth_link("v2"), false).await;
        let layers = list_layers(INSTANCE, &pool).await.unwrap();
        assert_eq!(layers[0].modrinth_version_id.as_deref(), Some("v1"));
        write_link(&pool, &InstanceLink::Unmanaged, false).await;
        assert_eq!(list_layers(INSTANCE, &pool).await.unwrap().len(), 1);
        let link = sqlite::instance_rows::get_instance_link(INSTANCE, &pool)
            .await
            .unwrap();
        assert!(matches!(
            link,
            InstanceLink::ModrinthModpack { version_id, .. } if version_id == "v1"
        ));
    }

    #[test]
    fn only_pack_links_have_a_layer_zero() {
        let modrinth = layer_source_of_link(&modrinth_link("v")).unwrap();
        assert_eq!(modrinth.source_type, LayerSourceType::Modrinth);
        assert_eq!(modrinth.name, None);
        let imported = layer_source_of_link(&imported_link()).unwrap();
        assert_eq!(imported.source_type, LayerSourceType::File);
        assert_eq!(imported.name.as_deref(), Some("Imported"));
        for link in [
            InstanceLink::Unmanaged,
            InstanceLink::ServerProject {
                project_id: "p".to_string(),
            },
            InstanceLink::SharedInstance {
                modpack_project_id: Some("p".to_string()),
                modpack_version_id: Some("v".to_string()),
            },
        ] {
            assert!(layer_source_of_link(&link).is_none(), "{link:?}");
        }
    }

    #[tokio::test]
    async fn single_pack_instances_keep_the_old_install_path() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            INSTANCE,
            InstanceKind::Client,
            &modrinth_link("v1"),
        )
        .await;
        assert!(!uses_layer_engine(INSTANCE, &pool).await.unwrap());
        assert!(!uses_layer_engine("local:missing", &pool).await.unwrap());

        add_upper_layer(&pool, INSTANCE).await;
        assert!(uses_layer_engine(INSTANCE, &pool).await.unwrap());
        write_link(&pool, &InstanceLink::Unmanaged, true).await;
        assert!(uses_layer_engine(INSTANCE, &pool).await.unwrap());
        write_link(
            &pool,
            &InstanceLink::SharedInstance {
                modpack_project_id: None,
                modpack_version_id: None,
            },
            true,
        )
        .await;
        assert!(!uses_layer_engine(INSTANCE, &pool).await.unwrap());

        let unmanaged = "local:unmanaged";
        insert_instance(
            &pool,
            unmanaged,
            InstanceKind::Client,
            &InstanceLink::Unmanaged,
        )
        .await;
        assert!(!uses_layer_engine(unmanaged, &pool).await.unwrap());
    }

    fn layer_import(plan_id: &str) -> LayerImport {
        LayerImport {
            plan_id: plan_id.to_string(),
            fingerprint: "fingerprint".to_string(),
            source: PackLayerSource::File {
                path: "pack.mrpack".into(),
            },
            source_sha512: "sha512".to_string(),
            layer: new_layer("modpack-layer:new", 1, LayerSourceType::File),
            links_instance: false,
            declarations: Vec::new(),
            diff: Diff::default(),
            loader_version: None,
            incompatible: None,
            needs_attention: false,
        }
    }

    #[test]
    fn stored_plans_are_bound_to_instance_layer_and_time() {
        let plan_id = uuid::Uuid::new_v4().to_string();
        store_plan(INSTANCE, PlanPurpose::Import, layer_import(&plan_id));
        let (purpose, import) = stored_plan(INSTANCE, &plan_id, None).unwrap();
        assert_eq!(purpose, PlanPurpose::Import);
        assert_eq!(import.plan_id, plan_id);
        for (instance_id, plan, layer_id) in [
            ("local:other", plan_id.as_str(), None),
            (INSTANCE, plan_id.as_str(), Some("modpack-layer:x")),
            (INSTANCE, "unknown", None),
        ] {
            let error = stored_plan(instance_id, plan, layer_id).unwrap_err();
            assert_eq!(crate::error_code(&error), "modpack_plan_expired");
        }

        let update_id = uuid::Uuid::new_v4().to_string();
        store_plan(
            INSTANCE,
            PlanPurpose::Update {
                layer_id: "modpack-layer:x".to_string(),
            },
            layer_import(&update_id),
        );
        assert!(
            stored_plan(INSTANCE, &update_id, Some("modpack-layer:x")).is_ok()
        );
        assert!(stored_plan(INSTANCE, &update_id, None).is_err());

        if let Some(created) =
            Instant::now().checked_sub(PLAN_TTL + Duration::from_secs(1))
        {
            let expired_id = uuid::Uuid::new_v4().to_string();
            PLANS.insert(
                expired_id.clone(),
                StoredPlan {
                    instance_id: INSTANCE.to_string(),
                    created,
                    purpose: PlanPurpose::Import,
                    import: layer_import(&expired_id),
                },
            );
            let error = stored_plan(INSTANCE, &expired_id, None).unwrap_err();
            assert_eq!(crate::error_code(&error), "modpack_plan_expired");
            store_plan(INSTANCE, PlanPurpose::Import, layer_import("prune"));
            assert!(
                !PLANS.contains_key(&expired_id),
                "expired plans are pruned"
            );
        }
    }

    #[test]
    fn incompatible_plans_are_refused() {
        assert!(refuse_incompatible(&layer_import("ok")).is_ok());
        let mut import = layer_import("bad");
        import.incompatible = Some(LayerIncompatibility {
            reason: IncompatibleReason::Loader,
            expected: "fabric".to_string(),
            found: "forge".to_string(),
        });
        let error = refuse_incompatible(&import).unwrap_err();
        assert!(crate::error::error_kinds(&error).any(|kind| matches!(
            kind,
            ErrorKind::ModpackLayerIncompatible { reason, expected, found }
                if reason == "loader" && expected == "fabric" && found == "forge"
        )));
    }

    #[test]
    fn local_packs_cannot_be_imported_into_their_source_or_twice() {
        let pack = crate::api::instance::local_modpacks::LocalModpack {
            id: "pack".to_string(),
            name: "Pack".to_string(),
            source_instance_id: Some(INSTANCE.to_string()),
            latest_revision: 1,
            next_revision: 2,
        };
        let error = ensure_local_importable(INSTANCE, &pack, &[]).unwrap_err();
        assert_eq!(crate::error_code(&error), "modpack_layer_self_import");

        assert!(ensure_local_importable("local:other", &pack, &[]).is_ok());
        let mut applied = layer("modpack-layer:a", 1, LayerSourceType::Local);
        applied.local_modpack_id = Some("pack".to_string());
        assert!(
            ensure_local_importable("local:other", &pack, &[applied]).is_err()
        );
    }

    fn pack_archive(manifest: Option<&[u8]>) -> bytes::Bytes {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let index = serde_json::json!({
            "game": "minecraft",
            "formatVersion": 1,
            "versionId": "1.0.0",
            "name": "Example",
            "files": [],
            "dependencies": {"minecraft": "1.21.1"},
        });
        writer.start_file("modrinth.index.json", options).unwrap();
        writer.write_all(index.to_string().as_bytes()).unwrap();
        if let Some(manifest) = manifest {
            writer
                .start_file(
                    crate::api::instance::local_modpacks::SAIKINTH_PACK_FILE,
                    options,
                )
                .unwrap();
            writer.write_all(manifest).unwrap();
        }
        writer.finish().unwrap().into_inner().into()
    }

    fn manifest(revision: i64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "id": "pack",
            "revision": revision,
            "name": "From manifest",
            "layers": [],
        }))
        .unwrap()
    }

    /// Stores revision `revision` of local pack `pack` with the SHA-512 of
    /// `archive`, and returns that hash.
    async fn store_revision(
        pool: &SqlitePool,
        source_instance_id: Option<&str>,
        revision: i64,
        archive: &bytes::Bytes,
    ) -> String {
        let sha512 =
            plan::archive_sha512(&CreatePackFile::Bytes(archive.clone()))
                .await
                .unwrap();
        sqlx::query("INSERT INTO store_blobs (sha512, size, modified_as) VALUES (?, ?, 0)")
            .bind(&sha512)
            .bind(archive.len() as i64)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO local_modpacks (id, name, source_instance_id, latest_revision, created, modified)
			VALUES ('pack', 'Stored pack', ?, ?, 0, 0)
			ON CONFLICT (id) DO UPDATE SET latest_revision = excluded.latest_revision",
        )
        .bind(source_instance_id)
        .bind(revision)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO local_modpack_revisions (local_modpack_id, revision, version_number, blob_sha512, game_version, loader, created)
			VALUES ('pack', ?, '1.0', ?, '1.21.1', 'fabric', 0)",
        )
        .bind(revision)
        .bind(&sha512)
        .execute(pool)
        .await
        .unwrap();
        sha512
    }

    async fn recognized(
        archive: &bytes::Bytes,
        sha512: &str,
        layers: &[ModpackLayer],
        state: &State,
    ) -> crate::Result<NewLayer> {
        let mut parsed = read_pack(
            &CreatePackFile::Bytes(archive.clone()),
            PackSide::Client,
        )
        .await?;
        let mut layer =
            new_layer("modpack-layer:new", 1, LayerSourceType::File);
        recognize_local_pack(
            INSTANCE,
            &mut parsed,
            sha512,
            &mut layer,
            layers,
            state,
        )
        .await?;
        Ok(layer)
    }

    #[tokio::test]
    async fn byte_identical_revisions_are_recognised_as_local_packs() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let archive = pack_archive(Some(&manifest(2)));
        let sha512 = store_revision(&state.pool, None, 2, &archive).await;

        let layer = recognized(&archive, &sha512, &[], &state).await.unwrap();
        assert_eq!(layer.source_type, LayerSourceType::Local);
        assert_eq!(layer.local_modpack_id.as_deref(), Some("pack"));
        assert_eq!(layer.local_revision, Some(2));
        assert_eq!(layer.name, "Stored pack");

        let layer = recognized(&archive, &sha512.to_uppercase(), &[], &state)
            .await
            .unwrap();
        assert_eq!(layer.source_type, LayerSourceType::Local);

        let mut applied =
            crate::api::instance::modpack_layers::test_support::layer(
                "modpack-layer:applied",
                1,
                LayerSourceType::Local,
            );
        applied.local_modpack_id = Some("pack".to_string());
        assert!(
            recognized(&archive, &sha512, &[applied], &state)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn anything_but_the_stored_revision_is_a_file() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let archive = pack_archive(Some(&manifest(1)));
        let sha512 = store_revision(&state.pool, None, 1, &archive).await;

        let edited = pack_archive(Some(&manifest(1)));
        let other_sha = "0".repeat(128);
        assert_eq!(
            recognized(&edited, &other_sha, &[], &state)
                .await
                .unwrap()
                .source_type,
            LayerSourceType::File,
            "a different archive naming the revision"
        );

        let unknown_revision = pack_archive(Some(&manifest(7)));
        assert_eq!(
            recognized(&unknown_revision, &sha512, &[], &state)
                .await
                .unwrap()
                .source_type,
            LayerSourceType::File
        );
        let no_manifest = pack_archive(None);
        assert_eq!(
            recognized(&no_manifest, &sha512, &[], &state)
                .await
                .unwrap()
                .source_type,
            LayerSourceType::File
        );

        let mut oversized = manifest(3);
        oversized.extend(std::iter::repeat_n(
            b' ',
            crate::api::instance::local_modpacks::MAX_MANIFEST_BYTES as usize,
        ));
        let mut invalid_utf8 = manifest(4);
        invalid_utf8.extend([b' ', 0xff, 0xfe]);
        for (revision, contents) in [
            (3, oversized),
            (4, invalid_utf8),
            (5, b"{\"id\": \"pack\", \"revision\": 5".to_vec()),
            (6, br#"{"id": "pack"}"#.to_vec()),
        ] {
            let archive = pack_archive(Some(&contents));
            let sha512 =
                store_revision(&state.pool, None, revision, &archive).await;
            assert_eq!(
                recognized(&archive, &sha512, &[], &state)
                    .await
                    .unwrap()
                    .source_type,
                LayerSourceType::File,
                "revision {revision}"
            );
        }
    }

    #[tokio::test]
    async fn a_pack_cannot_be_imported_into_the_instance_it_came_from() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        insert_instance(
            &state.pool,
            INSTANCE,
            InstanceKind::Client,
            &InstanceLink::Unmanaged,
        )
        .await;
        let archive = pack_archive(Some(&manifest(1)));
        let sha512 =
            store_revision(&state.pool, Some(INSTANCE), 1, &archive).await;
        let error = recognized(&archive, &sha512, &[], &state)
            .await
            .unwrap_err();
        assert_eq!(crate::error_code(&error), "modpack_layer_self_import");
    }

    #[tokio::test]
    async fn the_migration_turns_pack_links_into_layer_zero() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let migrator = sqlx::migrate!();
        migrator.run_to(20261215120000, &pool).await.unwrap();
        assert!(
            sqlx::query("SELECT 1 FROM instance_modpack_layers")
                .execute(&pool)
                .await
                .is_err(),
            "fixtures are written before the layer migration"
        );

        for (id, name, link_kind, project, version, imported_name) in [
            (
                "local:modrinth",
                "Modrinth pack",
                "modrinth_modpack",
                Some("p"),
                Some("v"),
                None,
            ),
            (
                "local:imported",
                "Imported pack",
                "imported_modpack",
                None,
                None,
                Some("Imported"),
            ),
            (
                "local:unmanaged",
                "Unmanaged",
                "unmanaged",
                None,
                None,
                None,
            ),
            ("local:server", "Server", "server_project", None, None, None),
        ] {
            sqlx::query(
                "INSERT INTO instances (id, path, applied_content_set_id, install_stage, launcher_feature_version, name, created, modified)
				VALUES (?, ?, ?, 'installed', 'none', ?, 0, 1234)",
            )
            .bind(id)
            .bind(id)
            .bind(content_set_id(id))
            .bind(name)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO instance_content_sets (id, instance_id, name, source_kind, status, game_version, loader, created, modified)
				VALUES (?, ?, 'Default', 'local', 'available', '1.21.1', 'fabric', 0, 0)",
            )
            .bind(content_set_id(id))
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO instance_links (instance_id, link_kind, modrinth_project_id, modrinth_version_id, server_project_id, imported_name, imported_version_number, imported_filename)
				VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(link_kind)
            .bind(project)
            .bind(version)
            .bind((link_kind == "server_project").then_some("server"))
            .bind(imported_name)
            .bind(imported_name.map(|_| "2.0"))
            .bind(imported_name.map(|_| "pack.mrpack"))
            .execute(&pool)
            .await
            .unwrap();
        }
        insert_file(
            &pool,
            "local:modrinth",
            "mods/a.jar.disabled",
            "aaa",
            "modrinth_modpack",
            Some("A"),
            Some("va"),
        )
        .await;
        insert_file(
            &pool,
            "local:modrinth",
            "mods/local.jar",
            "lll",
            "local",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            "local:modrinth",
            "mods/wrong-kind.jar",
            "www",
            "imported_modpack",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            "local:imported",
            "config/b.toml",
            "bbb",
            "imported_modpack",
            None,
            None,
        )
        .await;
        insert_file(
            &pool,
            "local:unmanaged",
            "mods/u.jar",
            "uuu",
            "modrinth_modpack",
            None,
            None,
        )
        .await;

        migrator.run(&pool).await.unwrap();

        let modrinth = list_layers("local:modrinth", &pool).await.unwrap();
        assert_eq!(modrinth.len(), 1);
        let layer = &modrinth[0];
        assert_eq!(layer.position, 0);
        assert_eq!(layer.source_type, LayerSourceType::Modrinth);
        assert_eq!(layer.modrinth_project_id.as_deref(), Some("p"));
        assert_eq!(layer.modrinth_version_id.as_deref(), Some("v"));
        assert_eq!(layer.name, "Modrinth pack");
        assert!(!layer.declarations_complete);
        assert!(layer.follow_updates);
        assert_eq!(layer.sync_status, LayerSyncStatus::UpToDate);
        let uuid = layer.id.strip_prefix("modpack-layer:").unwrap();
        assert!(uuid::Uuid::try_parse(uuid).is_ok(), "{}", layer.id);
        assert_eq!(uuid, uuid.to_lowercase());
        let declared =
            list_declared_files("local:modrinth", &pool).await.unwrap();
        assert_eq!(declared.len(), 1);
        let file = &declared[0].1;
        assert_eq!(file.relative_path, "mods/a.jar");
        assert_eq!(file.kind, DeclaredFileKind::Content);
        assert_eq!(file.sha1, "aaa");
        assert_eq!(file.project_id.as_deref(), Some("A"));
        assert_eq!(file.version_id.as_deref(), Some("va"));

        let imported = list_layers("local:imported", &pool).await.unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].source_type, LayerSourceType::File);
        assert_eq!(imported[0].name, "Imported");
        assert_eq!(imported[0].version_number.as_deref(), Some("2.0"));
        assert_eq!(imported[0].filename.as_deref(), Some("pack.mrpack"));
        let declared =
            list_declared_files("local:imported", &pool).await.unwrap();
        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0].1.relative_path, "config/b.toml");

        assert!(
            list_layers("local:unmanaged", &pool)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(list_layers("local:server", &pool).await.unwrap().is_empty());
        let applied_at: i64 = sqlx::query_scalar(
            "SELECT applied_at FROM instance_modpack_layers WHERE id = ?",
        )
        .bind(&layer.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(applied_at, 1234);
    }
}
