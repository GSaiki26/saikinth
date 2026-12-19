//! Plans a change to the layers of an instance: the files to install,
//! replace or remove, and the collisions the user has to decide.

use super::resolve::{self, ResolveInputs};
use super::storage::{
    DeclaredFile, DeclaredFileKind, LayerSourceType, ModpackLayer, NewLayer,
    Resolution, ResolutionDecider,
};
use crate::State;
use crate::api::instance::synced_servers::MODPACK_SERVER_PATHS;
use crate::pack::install_mrpack::PackSide;
use crate::state::instances::adapters::sqlite::content_rows;
use crate::state::{
    CachedEntry, ContentSourceKind, InstanceLink, InstanceMetadata, ModLoader,
    ProjectType, ReleaseChannel, Version,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a layer is imported from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PackLayerSource {
    #[serde(rename_all = "camelCase")]
    Modrinth {
        project_id: String,
        version_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Local {
        local_modpack_id: String,
        #[serde(default)]
        revision: Option<i64>,
    },
    File {
        path: PathBuf,
    },
}

/// What importing a layer would change, for the user to confirm.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackLayerPlan {
    pub plan_id: String,
    pub add: u32,
    pub replace: u32,
    pub remove: u32,
    pub auto_resolved: Vec<AutoResolved>,
    pub conflicts: Vec<PackConflict>,
    pub incompatible: Option<LayerIncompatibility>,
}

/// A project version picked without asking the user.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResolved {
    pub project_id: String,
    pub version_id: String,
}

/// A file several layers declare differently, for the user to decide.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackConflict {
    pub project_id: Option<String>,
    pub path: String,
    pub title: Option<String>,
    pub options: Vec<PackConflictOption>,
}

/// One layer's declaration in a conflict.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackConflictOption {
    pub layer_id: String,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub sha1: String,
}

/// Why a pack cannot be layered onto an instance. `expected` is the
/// instance's value, `found` the pack's.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerIncompatibility {
    pub reason: IncompatibleReason,
    pub expected: String,
    pub found: String,
}

/// What a pack needs that the instance does not have.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncompatibleReason {
    GameVersion,
    Loader,
}

/// The user's pick for a conflict: a version for project conflicts, a layer
/// for path conflicts.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictChoice {
    pub project_id: Option<String>,
    pub path: String,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub layer_id: Option<String>,
}

/// An installed file a planned action expects to find unchanged.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Existing {
    pub path: String,
    pub sha1: String,
    pub managed: bool,
}

/// The archive a pack file is read from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ArchiveRef {
    /// The pack being imported or updated.
    Subject,
    /// The archive of another layer's Modrinth version.
    Modrinth { version_id: String },
    /// The stored archive of another layer's local modpack revision.
    Local {
        local_modpack_id: String,
        revision: i64,
    },
    /// The stored archive of another layer imported from a pack file.
    File { layer_id: String },
}

/// Where an installed file's bytes come from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum InstallSource {
    /// An index file or override of a pack archive.
    PackFile { archive: ArchiveRef },
    /// The primary file of a Modrinth version.
    Version {
        project_id: String,
        version_id: String,
    },
}

/// One change a plan makes to the instance's files.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum FileAction {
    Install {
        path: String,
        /// Expected hash; `None` when the file is resolved from a version.
        sha1: Option<String>,
        source: InstallSource,
        replaces: Option<Existing>,
        disabled: bool,
        source_kind: ContentSourceKind,
        project_id: Option<String>,
        version_id: Option<String>,
    },
    Remove {
        existing: Existing,
    },
    /// Replaces the subject layer's modpack servers with those of the
    /// subject pack's `servers.dat` at `path`, or drops them when the pack
    /// being applied has no such file (an update without it, a removal).
    MergeServers {
        path: String,
    },
}

impl FileAction {
    /// Instance-relative paths the action writes.
    pub(crate) fn paths(&self) -> Vec<&str> {
        match self {
            Self::Install { path, replaces, .. } => {
                let mut paths = vec![path.as_str()];
                if let Some(replaces) = replaces {
                    paths.push(replaces.path.as_str());
                }
                paths
            }
            Self::Remove { existing } => vec![existing.path.as_str()],
            Self::MergeServers { .. } => vec!["servers.dat"],
        }
    }
}

/// A conflict with the actions each option takes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PlannedConflict {
    pub project_id: Option<String>,
    pub path: String,
    pub title: Option<String>,
    pub options: Vec<PlannedOption>,
    /// The option taken without a choice: the lowest layer for path
    /// conflicts, none for project conflicts.
    pub default: Option<usize>,
}

/// One layer's declaration in a conflict, with the actions taken when
/// it is picked.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PlannedOption {
    pub layer_id: String,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub sha1: String,
    pub actions: Vec<FileAction>,
    pub resolution: Option<Resolution>,
}

/// File changes and resolutions a layer change makes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Diff {
    pub actions: Vec<FileAction>,
    pub conflicts: Vec<PlannedConflict>,
    pub auto_resolved: Vec<AutoResolved>,
    pub resolutions: Vec<Resolution>,
    pub cleared_resolutions: Vec<String>,
}

impl Diff {
    /// Moves the default option of every conflict into the actions. Returns
    /// the project conflicts left undecided, whose files keep their current
    /// version.
    pub(crate) fn take_defaults(&mut self) -> Vec<PlannedConflict> {
        let mut undecided = Vec::new();
        for conflict in std::mem::take(&mut self.conflicts) {
            match conflict.default {
                Some(index) => {
                    if let Some(option) =
                        conflict.options.into_iter().nth(index)
                    {
                        self.actions.extend(option.actions);
                        self.resolutions.extend(option.resolution);
                    }
                }
                None => undecided.push(conflict),
            }
        }
        undecided
    }

    /// Applies the user's choices. Conflicts without a choice take their
    /// default; a project conflict without one is an error.
    pub(crate) fn choose(
        &mut self,
        choices: &[ConflictChoice],
    ) -> crate::Result<()> {
        self.apply_choices(choices, false).map(drop)
    }

    /// Applies the user's choices like [`Self::choose`], except a project
    /// conflict without one keeps its current version. Returns those
    /// conflicts (decision #16).
    pub(crate) fn choose_or_keep(
        &mut self,
        choices: &[ConflictChoice],
    ) -> crate::Result<Vec<PlannedConflict>> {
        self.apply_choices(choices, true)
    }

    fn apply_choices(
        &mut self,
        choices: &[ConflictChoice],
        keep_undecided: bool,
    ) -> crate::Result<Vec<PlannedConflict>> {
        let mut undecided = Vec::new();
        for conflict in std::mem::take(&mut self.conflicts) {
            let choice =
                choices.iter().find(|choice| match &conflict.project_id {
                    Some(project_id) => {
                        choice.project_id.as_ref() == Some(project_id)
                    }
                    None => {
                        choice.project_id.is_none()
                            && choice.path == conflict.path
                    }
                });
            let picked = match (&conflict.project_id, choice) {
                (Some(_), Some(choice)) => {
                    conflict.options.iter().position(|option| {
                        option.version_id.is_some()
                            && option.version_id == choice.version_id
                    })
                }
                (None, Some(choice)) => {
                    conflict.options.iter().position(|option| {
                        Some(&option.layer_id) == choice.layer_id.as_ref()
                    })
                }
                (_, None) => None,
            }
            .or(conflict.default);
            let Some(index) = picked else {
                if keep_undecided {
                    undecided.push(conflict);
                    continue;
                }
                tracing::info!(
                    path = %conflict.path,
                    "modpack layer conflict left without a choice."
                );
                return Err(
                    crate::ErrorKind::ModpackLayerConflictUnresolved.into()
                );
            };
            if let Some(mut option) = conflict.options.into_iter().nth(index) {
                self.actions.append(&mut option.actions);
                if let Some(mut resolution) = option.resolution {
                    if choice.is_some() {
                        resolution.decided_by = ResolutionDecider::User;
                    }
                    self.resolutions.push(resolution);
                }
            }
        }
        Ok(undecided)
    }

    /// Counts of files added, replaced and removed.
    pub(crate) fn counts(&self) -> (u32, u32, u32) {
        let mut counts = (0, 0, 0);
        for action in &self.actions {
            match action {
                FileAction::Install { replaces: None, .. } => counts.0 += 1,
                FileAction::Install {
                    replaces: Some(_), ..
                } => counts.1 += 1,
                FileAction::Remove { .. } => counts.2 += 1,
                FileAction::MergeServers { .. } => {}
            }
        }
        counts
    }
}

/// An installed content file with what is known about it.
#[derive(Clone, Debug)]
pub(crate) struct InstalledFile {
    pub path: String,
    pub sha1: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
}

/// What a plan is computed from.
pub(crate) struct InstanceState {
    pub metadata: InstanceMetadata,
    pub full_path: PathBuf,
    pub side: PackSide,
    pub layers: Vec<ModpackLayer>,
    pub declared: HashMap<String, Vec<DeclaredFile>>,
    pub resolutions: HashMap<String, Resolution>,
    pub installed: Vec<InstalledFile>,
}

impl InstanceState {
    /// Reads the instance, its layers, their declarations and resolutions,
    /// and its installed content files.
    pub(crate) async fn load(
        instance_id: &str,
        state: &State,
    ) -> crate::Result<Self> {
        let metadata = crate::state::get_instance(instance_id, &state.pool)
            .await?
            .ok_or_else(|| {
                crate::ErrorKind::InputError("unknown instance".to_string())
            })?;
        let full_path =
            crate::api::instance::get_full_path(instance_id).await?;
        let (layers, declared, resolutions, files, entries) = tokio::try_join!(
            super::list_layers(instance_id, &state.pool),
            super::list_declared_files(instance_id, &state.pool),
            super::storage::list_resolution_rows(instance_id, &state.pool),
            content_rows::get_instance_files(instance_id, &state.pool),
            content_rows::get_content_entries(
                &metadata.applied_content_set.id,
                &state.pool
            ),
        )?;
        let mut declared_by_layer = HashMap::<String, Vec<DeclaredFile>>::new();
        for (layer_id, file) in declared {
            declared_by_layer.entry(layer_id).or_default().push(file);
        }

        let entries_by_file = entries
            .into_iter()
            .filter_map(|entry| Some((entry.file_id.clone()?, entry)))
            .collect::<HashMap<_, _>>();
        let files = files
            .into_iter()
            .filter(|file| !file.missing)
            .collect::<Vec<_>>();
        let unknown_hashes = files
            .iter()
            .filter(|file| {
                entries_by_file
                    .get(&file.id)
                    .is_none_or(|entry| entry.project_id.is_none())
            })
            .map(|file| file.sha1.as_str())
            .collect::<Vec<_>>();
        let cached = if unknown_hashes.is_empty() {
            HashMap::new()
        } else {
            CachedEntry::get_file_many(
                &unknown_hashes,
                None,
                &state.pool,
                &state.api_semaphore,
            )
            .await?
            .into_iter()
            .map(|file| (file.hash.clone(), file))
            .collect::<HashMap<_, _>>()
        };
        let installed = files
            .into_iter()
            .map(|file| {
                let entry = entries_by_file.get(&file.id);
                let cached = cached.get(&file.sha1);
                InstalledFile {
                    path: canonical(&file.relative_path).to_string(),
                    project_id: entry
                        .and_then(|entry| entry.project_id.clone())
                        .or_else(|| cached.map(|file| file.project_id.clone())),
                    version_id: entry
                        .and_then(|entry| entry.version_id.clone())
                        .or_else(|| cached.map(|file| file.version_id.clone())),
                    sha1: file.sha1.to_ascii_lowercase(),
                }
            })
            .collect();

        Ok(Self {
            side: PackSide::of(metadata.instance.kind),
            metadata,
            full_path,
            layers,
            declared: declared_by_layer,
            resolutions,
            installed,
        })
    }

    /// Identifies the layer state a plan was made against.
    pub(crate) fn fingerprint(&self) -> String {
        let content_set = &self.metadata.applied_content_set;
        let mut parts = vec![
            content_set.game_version.clone(),
            content_set.loader.as_str().to_string(),
            content_set.loader_version.clone().unwrap_or_default(),
            format!("{:?}", self.metadata.link),
        ];
        for layer in &self.layers {
            parts.push(format!(
                "layer {} {} {} {:?} {:?} {}",
                layer.id,
                layer.position,
                layer.source_type.as_str(),
                layer.modrinth_version_id,
                layer.local_revision,
                layer.declarations_complete,
            ));
            let mut files = self
                .declared
                .get(&layer.id)
                .map(|files| {
                    files
                        .iter()
                        .map(|file| {
                            format!("{} {}", file.relative_path, file.sha1)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            files.sort_unstable();
            parts.extend(files);
        }
        let mut resolutions = self
            .resolutions
            .values()
            .map(|resolution| {
                format!(
                    "resolution {} {} {}",
                    resolution.project_id,
                    resolution.version_id,
                    resolution.inputs_key
                )
            })
            .collect::<Vec<_>>();
        resolutions.sort_unstable();
        parts.extend(resolutions);

        let mut hasher = sha1_smol::Sha1::new();
        for part in parts {
            hasher.update(part.as_bytes());
            hasher.update(b"\n");
        }
        hasher.digest().to_string()
    }

    /// The layer with `layer_id`, if the instance has it.
    pub(crate) fn layer(&self, layer_id: &str) -> Option<&ModpackLayer> {
        self.layers.iter().find(|layer| layer.id == layer_id)
    }

    /// The files `layer_id` declares; empty for an unknown layer.
    pub(crate) fn declarations(&self, layer_id: &str) -> &[DeclaredFile] {
        self.declared.get(layer_id).map_or(&[], Vec::as_slice)
    }
}

/// Strips the `.disabled` suffix of disabled content.
pub(crate) fn canonical(path: &str) -> &str {
    path.strip_suffix(".disabled").unwrap_or(path)
}

/// Refuses instances whose content another source owns, and members of a
/// shared instance whatever its link (decision #11).
pub(crate) fn ensure_layers_allowed(
    metadata: &InstanceMetadata,
) -> crate::Result<()> {
    let shared_member = metadata
        .shared_instance
        .as_ref()
        .is_some_and(|attachment| attachment.role.is_member());
    let allowed = !shared_member
        && match &metadata.link {
            InstanceLink::Unmanaged
            | InstanceLink::ModrinthModpack { .. }
            | InstanceLink::ImportedModpack { .. } => true,
            InstanceLink::SharedInstance { .. } => metadata
                .shared_instance
                .as_ref()
                .is_some_and(|attachment| !attachment.role.is_member()),
            InstanceLink::ServerProject { .. }
            | InstanceLink::ServerProjectModpack { .. }
            | InstanceLink::ModrinthHosting { .. } => false,
        };
    if !allowed {
        return Err(crate::ErrorKind::ModpackLayerNotAllowed.into());
    }
    if metadata.content_locked {
        return Err(crate::ErrorKind::InputError(
            "content in quarantined instances cannot be changed".to_string(),
        )
        .into());
    }
    Ok(())
}

/// The game version and loader a pack's dependencies require.
pub(crate) struct PackRequirements {
    pub game_version: Option<String>,
    pub loader: ModLoader,
    pub loader_version: Option<String>,
}

impl PackRequirements {
    /// Reads the requirements from a pack's `dependencies`. A pack without
    /// a loader dependency is vanilla.
    pub(crate) fn of(
        dependencies: &HashMap<
            crate::pack::install_from::PackDependency,
            String,
        >,
    ) -> Self {
        use crate::pack::install_from::PackDependency;
        let mut requirements = Self {
            game_version: None,
            loader: ModLoader::Vanilla,
            loader_version: None,
        };
        for (dependency, value) in dependencies {
            let loader = match dependency {
                PackDependency::Minecraft => {
                    requirements.game_version = Some(value.clone());
                    continue;
                }
                PackDependency::Forge => ModLoader::Forge,
                PackDependency::NeoForge => ModLoader::NeoForge,
                PackDependency::FabricLoader => ModLoader::Fabric,
                PackDependency::QuiltLoader => ModLoader::Quilt,
            };
            requirements.loader = loader;
            requirements.loader_version = Some(value.clone());
        }
        requirements
    }

    /// Why the pack cannot join the instance, if it cannot (decision #4).
    pub(crate) fn incompatibility(
        &self,
        metadata: &InstanceMetadata,
    ) -> Option<LayerIncompatibility> {
        let content_set = &metadata.applied_content_set;
        if let Some(game_version) = &self.game_version
            && *game_version != content_set.game_version
        {
            return Some(LayerIncompatibility {
                reason: IncompatibleReason::GameVersion,
                expected: content_set.game_version.clone(),
                found: game_version.clone(),
            });
        }
        let compatible = self.loader == ModLoader::Vanilla
            || self.loader == content_set.loader
            || (content_set.loader == ModLoader::Quilt
                && self.loader == ModLoader::Fabric);
        (!compatible).then(|| LayerIncompatibility {
            reason: IncompatibleReason::Loader,
            expected: content_set.loader.as_str().to_string(),
            found: self.loader.as_str().to_string(),
        })
    }

    /// The pack's loader version when it is newer than the instance's, so
    /// the highest wins (decision #4).
    pub(crate) fn newer_loader_version(
        &self,
        metadata: &InstanceMetadata,
    ) -> Option<String> {
        let content_set = &metadata.applied_content_set;
        if self.loader != content_set.loader {
            return None;
        }
        let pack = self.loader_version.as_deref()?;
        match content_set.loader_version.as_deref() {
            Some(current)
                if resolve::compare_loader_versions(pack, current)
                    != std::cmp::Ordering::Greater =>
            {
                None
            }
            _ => Some(pack.to_string()),
        }
    }
}

/// The layer being added, updated or removed.
pub(crate) struct Subject<'a> {
    pub layer_id: &'a str,
    pub position: u32,
    pub source_kind: ContentSourceKind,
    /// Declarations before the change; empty for an import.
    pub before: &'a [DeclaredFile],
    /// Declarations after the change; `None` when the layer is removed.
    pub after: Option<&'a [DeclaredFile]>,
    /// What happens to the layer's `servers.dat` files.
    pub servers: ServersHandling,
}

/// How a layer change treats the `servers.dat` files of its pack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ServersHandling {
    /// Merged into the instance's modpack servers on clients, installed as
    /// files on servers (decision #1).
    Merge,
    /// Left out, like a pack install that ignores its servers.
    Ignore,
}

/// Source kind content of a layer is recorded with.
pub(crate) fn layer_source_kind(
    source_type: LayerSourceType,
) -> ContentSourceKind {
    match source_type {
        LayerSourceType::Modrinth => ContentSourceKind::ModrinthModpack,
        LayerSourceType::Local | LayerSourceType::File => {
            ContentSourceKind::ImportedModpack
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Project(String),
    Path(String),
}

fn key_of(file: &DeclaredFile) -> Key {
    match (&file.kind, &file.project_id) {
        (DeclaredFileKind::Content, Some(project_id)) => {
            Key::Project(project_id.clone())
        }
        (DeclaredFileKind::Content | DeclaredFileKind::Override, _) => {
            Key::Path(file.relative_path.clone())
        }
    }
}

/// A layer's view while diffing: the subject uses its declarations for the
/// side of the change being computed.
struct LayerView<'a> {
    id: &'a str,
    position: u32,
    source_type: Option<LayerSourceType>,
    modrinth_version_id: Option<&'a str>,
    local: Option<(&'a str, i64)>,
    source_kind: ContentSourceKind,
    is_subject: bool,
    files: &'a [DeclaredFile],
}

#[derive(Clone, Copy)]
struct Candidate<'a> {
    layer: &'a LayerView<'a>,
    file: &'a DeclaredFile,
}

enum Desired<'a> {
    Candidate(Candidate<'a>),
    Version(Box<Version>, Candidate<'a>),
}

/// Computes the file changes a layer change makes. Only files the subject
/// declares before or after the change are looked at; everything else keeps
/// its current state.
pub(crate) async fn diff(
    instance: &InstanceState,
    subject: &Subject<'_>,
    state: &State,
) -> crate::Result<Diff> {
    let others = instance
        .layers
        .iter()
        .filter(|layer| layer.id != subject.layer_id)
        .map(|layer| LayerView {
            id: &layer.id,
            position: layer.position,
            source_type: Some(layer.source_type),
            modrinth_version_id: layer.modrinth_version_id.as_deref(),
            local: layer.local_modpack_id.as_deref().zip(layer.local_revision),
            source_kind: layer_source_kind(layer.source_type),
            is_subject: false,
            files: instance.declarations(&layer.id),
        })
        .collect::<Vec<_>>();
    let subject_view = |files| LayerView {
        id: subject.layer_id,
        position: subject.position,
        source_type: None,
        modrinth_version_id: None,
        local: None,
        source_kind: subject.source_kind,
        is_subject: true,
        files,
    };
    let before_subject = subject_view(subject.before);
    let after_subject = subject.after.map(subject_view);
    let mut before = others.iter().collect::<Vec<_>>();
    before.push(&before_subject);
    before.sort_by_key(|layer| layer.position);
    let mut after = others.iter().collect::<Vec<_>>();
    after.extend(after_subject.as_ref());
    after.sort_by_key(|layer| layer.position);

    let merges_servers = instance.side == PackSide::Client
        && subject.servers == ServersHandling::Merge;
    let skips_server_files =
        merges_servers || subject.servers == ServersHandling::Ignore;
    let is_server_key = |key: &Key| {
        skips_server_files
            && matches!(key, Key::Path(path) if MODPACK_SERVER_PATHS.contains(&path.as_str()))
    };
    let touched = subject
        .before
        .iter()
        .chain(subject.after.unwrap_or_default())
        .map(key_of)
        .filter(|key| !is_server_key(key))
        .collect::<BTreeSet<_>>();

    let mut planner = Planner {
        instance,
        state,
        after_versions: None,
        archived_file_layers: crate::state::content_store::retained_owners(
            &state.pool,
            super::storage::LAYER_ARCHIVE_OWNER_KIND,
        )
        .await?
        .into_iter()
        .collect(),
        diff: Diff::default(),
    };
    let servers_path = |files: &[DeclaredFile]| {
        MODPACK_SERVER_PATHS
            .into_iter()
            .find(|path| files.iter().any(|file| file.relative_path == *path))
    };
    if merges_servers
        && let Some(path) = servers_path(subject.after.unwrap_or_default())
            .or_else(|| servers_path(subject.before))
    {
        planner.diff.actions.push(FileAction::MergeServers {
            path: path.to_string(),
        });
    }

    for key in touched {
        let before_candidates = candidates(&before, &key);
        let after_candidates = candidates(&after, &key);
        planner
            .plan_key(&key, &before_candidates, &after_candidates, &after)
            .await?;
    }

    Ok(planner.diff)
}

fn candidates<'a>(
    layers: &[&'a LayerView<'a>],
    key: &Key,
) -> Vec<Candidate<'a>> {
    layers
        .iter()
        .filter_map(|layer| {
            layer
                .files
                .iter()
                .find(|file| key_of(file) == *key)
                .map(|file| Candidate { layer, file })
        })
        .collect()
}

/// Candidates grouped by identical files, lowest layer first.
fn distinct<'a>(candidates: &[Candidate<'a>]) -> Vec<Candidate<'a>> {
    let mut seen = HashSet::new();
    candidates
        .iter()
        .filter(|candidate| {
            seen.insert(candidate.file.sha1.to_ascii_lowercase())
        })
        .copied()
        .collect()
}

struct Planner<'s> {
    instance: &'s InstanceState,
    state: &'s State,
    /// Versions of every file the layers declare after the change, read
    /// when the first project collision needs their dependencies.
    after_versions: Option<HashMap<String, Version>>,
    /// File layers whose pack archive is stored.
    archived_file_layers: HashSet<String>,
    diff: Diff,
}

impl Planner<'_> {
    async fn plan_key<'a>(
        &mut self,
        key: &Key,
        before: &[Candidate<'a>],
        after: &[Candidate<'a>],
        after_layers: &[&'a LayerView<'a>],
    ) -> crate::Result<()> {
        let groups = distinct(after);
        if let Key::Project(project_id) = key
            && groups.len() <= 1
            && self.instance.resolutions.contains_key(project_id)
        {
            self.diff.cleared_resolutions.push(project_id.clone());
        }
        let current = self.current(key, before, after).await?;
        if let Some(current) = &current {
            let unedited = before.iter().any(|candidate| {
                candidate.file.sha1.eq_ignore_ascii_case(&current.sha1)
            }) || matches!(key, Key::Project(project_id)
            if self.instance.resolutions.get(project_id).is_some_and(
                |resolution| self.installed_version(&current.path) == Some(resolution.version_id.as_str())
            ));
            if !unedited {
                return Ok(());
            }
        }

        match (key, groups.as_slice()) {
            (_, []) => {
                if let Some(current) = current {
                    self.diff
                        .actions
                        .push(FileAction::Remove { existing: current });
                }
            }
            (_, [only]) => {
                let desired = Desired::Candidate(*only);
                self.diff
                    .actions
                    .extend(self.action(&desired, current, after));
            }
            (Key::Path(path), groups) => {
                let options = groups
                    .iter()
                    .map(|candidate| PlannedOption {
                        layer_id: candidate.layer.id.to_string(),
                        version_id: None,
                        version_number: None,
                        sha1: candidate.file.sha1.clone(),
                        actions: self
                            .action(
                                &Desired::Candidate(*candidate),
                                current.clone(),
                                after,
                            )
                            .into_iter()
                            .collect(),
                        resolution: None,
                    })
                    .collect::<Vec<_>>();
                let conflict = PlannedConflict {
                    project_id: None,
                    path: path.clone(),
                    title: None,
                    options,
                    default: Some(0),
                };
                if groups.iter().any(|candidate| candidate.layer.is_subject) {
                    self.diff.conflicts.push(conflict);
                } else {
                    let mut defaults = Diff {
                        conflicts: vec![conflict],
                        ..Diff::default()
                    };
                    defaults.take_defaults();
                    self.diff.actions.append(&mut defaults.actions);
                }
            }
            (Key::Project(project_id), groups) => {
                self.plan_collision(
                    project_id,
                    groups,
                    current,
                    after,
                    after_layers,
                )
                .await?;
            }
        }

        Ok(())
    }

    /// Resolves a project several layers declare in different versions
    /// (decision #5).
    async fn plan_collision<'a>(
        &mut self,
        project_id: &str,
        groups: &[Candidate<'a>],
        current: Option<Existing>,
        after: &[Candidate<'a>],
        after_layers: &[&'a LayerView<'a>],
    ) -> crate::Result<()> {
        self.load_after_versions(after_layers).await?;
        let after_versions = self.after_versions.take().unwrap_or_default();
        let result = self
            .plan_collision_with(
                project_id,
                groups,
                current,
                after,
                &after_versions,
            )
            .await;
        self.after_versions = Some(after_versions);
        result
    }

    async fn plan_collision_with<'a>(
        &mut self,
        project_id: &str,
        groups: &[Candidate<'a>],
        current: Option<Existing>,
        after: &[Candidate<'a>],
        after_versions: &HashMap<String, Version>,
    ) -> crate::Result<()> {
        let pinned = pinned_versions(project_id, after_versions, after);
        let metadata = &self.instance.metadata;
        let content_set = &metadata.applied_content_set;
        let channel = groups
            .iter()
            .filter_map(|candidate| {
                after_versions.get(candidate.file.version_id.as_deref()?)
            })
            .fold(metadata.instance.update_channel, |channel, version| {
                channel.least_stable(ReleaseChannel::from_version_type(
                    &version.version_type,
                ))
            });
        let inputs_key = inputs_key(
            project_id,
            &content_set.game_version,
            content_set.loader,
            channel,
            groups,
            &pinned,
        );
        let project_type =
            ProjectType::get_from_parent_folder(&groups[0].file.relative_path);

        let reused = match self.instance.resolutions.get(project_id) {
            Some(resolution) if resolution.inputs_key == inputs_key => self
                .desired_version(&resolution.version_id, groups)
                .await?
                .map(|desired| (desired, resolution.decided_by)),
            Some(_) | None => None,
        };
        let resolved = match reused {
            Some(resolved) => Some(resolved),
            None => resolve::resolve(
                &ResolveInputs {
                    project_id,
                    project_type,
                    game_version: &content_set.game_version,
                    loader: content_set.loader,
                    channel,
                    pinned: &pinned,
                },
                self.state,
            )
            .await?
            .map(|version| {
                let desired = match groups.iter().find(|candidate| {
                    candidate.file.version_id.as_deref() == Some(&version.id)
                }) {
                    Some(candidate) => Desired::Candidate(*candidate),
                    None => Desired::Version(Box::new(version), groups[0]),
                };
                (desired, ResolutionDecider::Auto)
            }),
        };

        match resolved {
            Some((desired, decided_by)) => {
                let version_id = match &desired {
                    Desired::Candidate(candidate) => {
                        candidate.file.version_id.clone()
                    }
                    Desired::Version(version, _) => Some(version.id.clone()),
                };
                if let Some(version_id) = version_id {
                    if decided_by == ResolutionDecider::Auto {
                        self.diff.auto_resolved.push(AutoResolved {
                            project_id: project_id.to_string(),
                            version_id: version_id.clone(),
                        });
                    }
                    self.diff.resolutions.push(Resolution {
                        project_id: project_id.to_string(),
                        version_id,
                        decided_by,
                        inputs_key,
                    });
                }
                self.diff
                    .actions
                    .extend(self.action(&desired, current, after));
            }
            None => {
                let options = groups
                    .iter()
                    .map(|candidate| PlannedOption {
                        layer_id: candidate.layer.id.to_string(),
                        version_id: candidate.file.version_id.clone(),
                        version_number: candidate
                            .file
                            .version_id
                            .as_deref()
                            .and_then(|id| after_versions.get(id))
                            .map(|version| version.version_number.clone()),
                        sha1: candidate.file.sha1.clone(),
                        actions: self
                            .action(
                                &Desired::Candidate(*candidate),
                                current.clone(),
                                after,
                            )
                            .into_iter()
                            .collect(),
                        resolution: candidate.file.version_id.clone().map(
                            |version_id| Resolution {
                                project_id: project_id.to_string(),
                                version_id,
                                decided_by: ResolutionDecider::User,
                                inputs_key: inputs_key.clone(),
                            },
                        ),
                    })
                    .collect();
                self.diff.conflicts.push(PlannedConflict {
                    project_id: Some(project_id.to_string()),
                    path: groups[0].file.relative_path.clone(),
                    title: None,
                    options,
                    default: None,
                });
            }
        }

        Ok(())
    }

    /// The candidate declaring `version_id`, or that version from Modrinth.
    async fn desired_version<'a>(
        &self,
        version_id: &str,
        groups: &[Candidate<'a>],
    ) -> crate::Result<Option<Desired<'a>>> {
        if let Some(candidate) = groups.iter().find(|candidate| {
            candidate.file.version_id.as_deref() == Some(version_id)
        }) {
            return Ok(Some(Desired::Candidate(*candidate)));
        }
        Ok(CachedEntry::get_version(
            version_id,
            None,
            &self.state.pool,
            &self.state.api_semaphore,
        )
        .await?
        .map(|version| Desired::Version(Box::new(version), groups[0])))
    }

    async fn load_after_versions(
        &mut self,
        after_layers: &[&LayerView<'_>],
    ) -> crate::Result<()> {
        if self.after_versions.is_none() {
            let ids = after_layers
                .iter()
                .flat_map(|layer| layer.files)
                .filter_map(|file| file.version_id.as_deref())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let versions = if ids.is_empty() {
                Vec::new()
            } else {
                CachedEntry::get_version_many(
                    &ids,
                    None,
                    &self.state.pool,
                    &self.state.api_semaphore,
                )
                .await?
            };
            self.after_versions = Some(
                versions
                    .into_iter()
                    .map(|version| (version.id.clone(), version))
                    .collect(),
            );
        }
        Ok(())
    }

    /// The installed file for a key, if any. Project files are found by
    /// project, falling back to the declared paths.
    async fn current(
        &self,
        key: &Key,
        before: &[Candidate<'_>],
        after: &[Candidate<'_>],
    ) -> crate::Result<Option<Existing>> {
        let by_path = |path: &str| {
            self.instance
                .installed
                .iter()
                .find(|file| file.path == path)
        };
        match key {
            Key::Project(project_id) => {
                let mut matching = self
                    .instance
                    .installed
                    .iter()
                    .filter(|file| {
                        file.project_id.as_deref() == Some(project_id)
                    })
                    .collect::<Vec<_>>();
                matching.sort_by(|a, b| a.path.cmp(&b.path));
                let found = matching.first().copied().or_else(|| {
                    before.iter().chain(after).find_map(|candidate| {
                        by_path(&candidate.file.relative_path)
                    })
                });
                Ok(found.map(|file| Existing {
                    path: file.path.clone(),
                    sha1: file.sha1.clone(),
                    managed: true,
                }))
            }
            Key::Path(path) => {
                if crate::state::content_store::is_managed_content_path(path) {
                    return Ok(by_path(path).map(|file| Existing {
                        path: file.path.clone(),
                        sha1: file.sha1.clone(),
                        managed: true,
                    }));
                }
                Ok(hash_instance_file(&self.instance.full_path, path)
                    .await?
                    .map(|sha1| Existing {
                        path: path.clone(),
                        sha1,
                        managed: false,
                    }))
            }
        }
    }

    fn installed_version(&self, path: &str) -> Option<&str> {
        self.instance
            .installed
            .iter()
            .find(|file| file.path == path)
            .and_then(|file| file.version_id.as_deref())
    }

    /// The action that brings the current file to the desired one, if any.
    fn action(
        &self,
        desired: &Desired<'_>,
        current: Option<Existing>,
        after: &[Candidate<'_>],
    ) -> Option<FileAction> {
        let disabled = self.instance.side == PackSide::Server
            && match desired {
                Desired::Candidate(candidate) => {
                    candidate.file.side_unsupported
                }
                Desired::Version(..) => after
                    .iter()
                    .any(|candidate| candidate.file.side_unsupported),
            };
        match desired {
            Desired::Candidate(candidate) => {
                let file = candidate.file;
                if current.as_ref().is_some_and(|current| {
                    current.sha1.eq_ignore_ascii_case(&file.sha1)
                }) {
                    return None;
                }
                let source = if candidate.layer.is_subject {
                    InstallSource::PackFile {
                        archive: ArchiveRef::Subject,
                    }
                } else if let (
                    DeclaredFileKind::Content,
                    Some(project_id),
                    Some(version_id),
                ) = (file.kind, &file.project_id, &file.version_id)
                {
                    InstallSource::Version {
                        project_id: project_id.clone(),
                        version_id: version_id.clone(),
                    }
                } else if let (
                    Some(LayerSourceType::Modrinth),
                    Some(version_id),
                ) = (
                    candidate.layer.source_type,
                    candidate.layer.modrinth_version_id,
                ) {
                    InstallSource::PackFile {
                        archive: ArchiveRef::Modrinth {
                            version_id: version_id.to_string(),
                        },
                    }
                } else if let (
                    Some(LayerSourceType::Local),
                    Some((local_modpack_id, revision)),
                ) =
                    (candidate.layer.source_type, candidate.layer.local)
                {
                    InstallSource::PackFile {
                        archive: ArchiveRef::Local {
                            local_modpack_id: local_modpack_id.to_string(),
                            revision,
                        },
                    }
                } else if candidate.layer.source_type
                    == Some(LayerSourceType::File)
                    && self.archived_file_layers.contains(candidate.layer.id)
                {
                    InstallSource::PackFile {
                        archive: ArchiveRef::File {
                            layer_id: candidate.layer.id.to_string(),
                        },
                    }
                } else {
                    tracing::warn!(
                        layer_id = %candidate.layer.id,
                        path = %file.relative_path,
                        "modpack layer file has no source, kept installed file."
                    );
                    return None;
                };
                Some(FileAction::Install {
                    path: file.relative_path.clone(),
                    sha1: Some(file.sha1.to_ascii_lowercase()),
                    source,
                    replaces: current,
                    disabled,
                    source_kind: candidate.layer.source_kind,
                    project_id: file.project_id.clone(),
                    version_id: file.version_id.clone(),
                })
            }
            Desired::Version(version, anchor) => {
                let primary = version
                    .files
                    .iter()
                    .find(|file| file.primary)
                    .or_else(|| version.files.first())?;
                if current.as_ref().is_some_and(|current| {
                    primary.hashes.get("sha1").is_some_and(|sha1| {
                        sha1.eq_ignore_ascii_case(&current.sha1)
                    })
                }) {
                    return None;
                }
                let folder = Path::new(&anchor.file.relative_path)
                    .parent()
                    .and_then(Path::to_str)
                    .unwrap_or_default();
                if !path_util::is_safe_file_name(&primary.filename) {
                    return None;
                }
                Some(FileAction::Install {
                    path: format!("{folder}/{}", primary.filename),
                    sha1: primary
                        .hashes
                        .get("sha1")
                        .map(|sha1| sha1.to_ascii_lowercase()),
                    source: InstallSource::Version {
                        project_id: version.project_id.clone(),
                        version_id: version.id.clone(),
                    },
                    replaces: current,
                    disabled,
                    source_kind: anchor.layer.source_kind,
                    project_id: Some(version.project_id.clone()),
                    version_id: Some(version.id.clone()),
                })
            }
        }
    }
}

/// Exact versions of `project_id` other declared files depend on.
fn pinned_versions(
    project_id: &str,
    versions: &HashMap<String, Version>,
    colliding: &[Candidate<'_>],
) -> Vec<String> {
    let own = colliding
        .iter()
        .filter_map(|candidate| candidate.file.version_id.as_deref())
        .collect::<HashSet<_>>();
    let mut pinned = versions
        .values()
        .filter(|version| {
            !own.contains(version.id.as_str())
                && version.project_id != project_id
        })
        .flat_map(|version| &version.dependencies)
        .filter(|dependency| {
            dependency.project_id.as_deref() == Some(project_id)
        })
        .filter_map(|dependency| dependency.version_id.clone())
        .collect::<Vec<_>>();
    pinned.sort_unstable();
    pinned.dedup();
    pinned
}

/// Identifies what a resolution was decided from, so it is reused only
/// while nothing it depends on changed.
fn inputs_key(
    project_id: &str,
    game_version: &str,
    loader: ModLoader,
    channel: ReleaseChannel,
    groups: &[Candidate<'_>],
    pinned: &[String],
) -> String {
    let mut declared = groups
        .iter()
        .map(|candidate| {
            format!(
                "{}:{}",
                candidate.file.version_id.as_deref().unwrap_or_default(),
                candidate.file.sha1.to_ascii_lowercase()
            )
        })
        .collect::<Vec<_>>();
    declared.sort_unstable();
    let mut hasher = sha1_smol::Sha1::new();
    for part in [
        project_id,
        game_version,
        loader.as_str(),
        channel.key(),
        &declared.join(","),
        &pinned.join(","),
    ] {
        hasher.update(part.as_bytes());
        hasher.update(b"\n");
    }
    hasher.digest().to_string()
}

/// SHA-1 of an instance file, or `None` when it does not exist.
pub(crate) async fn hash_instance_file(
    instance_path: &Path,
    relative_path: &str,
) -> crate::Result<Option<String>> {
    hash_file(instance_path.join(relative_path)).await
}

/// SHA-1 of a file, or `None` when it does not exist.
pub(crate) async fn hash_file(path: PathBuf) -> crate::Result<Option<String>> {
    tokio::task::spawn_blocking(move || -> crate::Result<Option<String>> {
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => {
                return Err(
                    crate::util::io::IOError::with_path(error, &path).into()
                );
            }
        };
        if !file
            .metadata()
            .map_err(|error| crate::util::io::IOError::with_path(error, &path))?
            .is_file()
        {
            return Ok(None);
        }
        let mut hasher = sha1_smol::Sha1::new();
        let mut buffer = vec![0; 262_144];
        loop {
            let read = std::io::Read::read(&mut file, &mut buffer).map_err(
                |error| crate::util::io::IOError::with_path(error, &path),
            )?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(Some(hasher.digest().to_string()))
    })
    .await?
}

/// SHA-512 of a pack archive, binding a plan to the bytes it was made from.
pub(crate) async fn archive_sha512(
    file: &crate::pack::install_from::CreatePackFile,
) -> crate::Result<String> {
    use crate::pack::install_from::CreatePackFile;
    use sha2::Digest;
    match file {
        CreatePackFile::Downloaded(file) => Ok(file.sha512.clone()),
        CreatePackFile::Bytes(bytes) => {
            Ok(crate::util::content_hash::encode_hex(
                sha2::Sha512::digest(bytes).as_slice(),
            ))
        }
        CreatePackFile::Path(path) => {
            let path = path.clone();
            tokio::task::spawn_blocking(move || -> crate::Result<String> {
                let mut file = std::fs::File::open(&path).map_err(|error| {
                    crate::util::io::IOError::with_path(error, &path)
                })?;
                let mut hasher = sha2::Sha512::new();
                let mut buffer = vec![0; 262_144];
                loop {
                    let read = std::io::Read::read(&mut file, &mut buffer)
                        .map_err(|error| {
                            crate::util::io::IOError::with_path(error, &path)
                        })?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                }
                Ok(crate::util::content_hash::encode_hex(
                    hasher.finalize().as_slice(),
                ))
            })
            .await?
        }
    }
}

/// Titles of the projects in conflicts, from the cache.
pub(crate) async fn conflict_titles(
    conflicts: &mut [PlannedConflict],
    state: &State,
) -> crate::Result<()> {
    let ids = conflicts
        .iter()
        .filter_map(|conflict| conflict.project_id.as_deref())
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(());
    }
    let titles = CachedEntry::get_project_many(
        &ids,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    .into_iter()
    .map(|project| (project.id, project.title))
    .collect::<HashMap<_, _>>();
    for conflict in conflicts {
        conflict.title = conflict
            .project_id
            .as_ref()
            .and_then(|id| titles.get(id).cloned());
    }
    Ok(())
}

/// A planned import: the new layer, what it declares and how it changes the
/// instance's files. Carried by the install job that applies it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerImport {
    pub(crate) plan_id: String,
    pub(crate) fingerprint: String,
    pub(crate) source: PackLayerSource,
    /// SHA-512 of the reviewed pack archive; applying any other bytes is
    /// refused.
    pub(crate) source_sha512: String,
    pub(crate) layer: NewLayer,
    /// Whether the layer becomes the instance's modpack link (layer 0).
    pub(crate) links_instance: bool,
    pub(crate) declarations: Vec<DeclaredFile>,
    pub(crate) diff: Diff,
    pub(crate) loader_version: Option<String>,
    /// Kept with the stored plan so importing it is refused.
    #[serde(skip)]
    pub(crate) incompatible: Option<LayerIncompatibility>,
    /// An update left a collision on its current version (decision #16).
    #[serde(default)]
    pub(crate) needs_attention: bool,
}

impl LayerImport {
    /// What the user reviews: counts, auto-resolved versions, conflicts and
    /// incompatibility.
    pub(crate) fn summary(&self) -> PackLayerPlan {
        let (add, replace, remove) = self.diff.counts();
        PackLayerPlan {
            plan_id: self.plan_id.clone(),
            add,
            replace,
            remove,
            auto_resolved: self.diff.auto_resolved.clone(),
            conflicts: self
                .diff
                .conflicts
                .iter()
                .map(|conflict| PackConflict {
                    project_id: conflict.project_id.clone(),
                    path: conflict.path.clone(),
                    title: conflict.title.clone(),
                    options: conflict
                        .options
                        .iter()
                        .map(|option| PackConflictOption {
                            layer_id: option.layer_id.clone(),
                            version_id: option.version_id.clone(),
                            version_number: option.version_number.clone(),
                            sha1: option.sha1.clone(),
                        })
                        .collect(),
                })
                .collect(),
            incompatible: self.incompatible.clone(),
        }
    }

    /// Instance-relative paths the import writes.
    pub(crate) fn paths(&self) -> Vec<String> {
        self.diff
            .actions
            .iter()
            .flat_map(FileAction::paths)
            .map(str::to_string)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::test_support::{
        GAME_VERSION, content, layer, metadata, modrinth_link, override_file,
        shared,
    };
    use crate::pack::install_from::PackDependency;
    use crate::state::{InstanceLink, SharedInstanceRole};

    fn sha1_of(contents: &str) -> String {
        sha1_smol::Sha1::from(contents).digest().to_string()
    }

    fn instance_state(
        full_path: &Path,
        side: PackSide,
        layers: Vec<(ModpackLayer, Vec<DeclaredFile>)>,
        installed: Vec<InstalledFile>,
    ) -> InstanceState {
        let mut declared = HashMap::new();
        let mut rows = Vec::new();
        for (layer, files) in layers {
            declared.insert(layer.id.clone(), files);
            rows.push(layer);
        }
        InstanceState {
            metadata: metadata(
                modrinth_link("l0-version"),
                ModLoader::Fabric,
                Some("0.16.9"),
            ),
            full_path: full_path.to_path_buf(),
            side,
            layers: rows,
            declared,
            resolutions: HashMap::new(),
            installed,
        }
    }

    fn installed(
        path: &str,
        sha1: &str,
        project_id: Option<&str>,
        version_id: Option<&str>,
    ) -> InstalledFile {
        InstalledFile {
            path: path.to_string(),
            sha1: sha1.to_string(),
            project_id: project_id.map(str::to_string),
            version_id: version_id.map(str::to_string),
        }
    }

    fn base_layer() -> (ModpackLayer, Vec<DeclaredFile>) {
        let mut base = layer("l0", 0, LayerSourceType::Modrinth);
        base.modrinth_version_id = Some("l0-version".to_string());
        (
            base,
            vec![content("mods/base.jar", "base1", "BASE", "vbase")],
        )
    }

    fn subject<'a>(
        position: u32,
        before: &'a [DeclaredFile],
        after: Option<&'a [DeclaredFile]>,
        servers: ServersHandling,
    ) -> Subject<'a> {
        Subject {
            layer_id: "subject",
            position,
            source_kind: ContentSourceKind::ImportedModpack,
            before,
            after,
            servers,
        }
    }

    /// `(path, sha1, replaced path)` of an install.
    fn install_of(
        action: &FileAction,
    ) -> Option<(&str, Option<&str>, Option<&str>)> {
        match action {
            FileAction::Install {
                path,
                sha1,
                replaces,
                ..
            } => Some((
                path.as_str(),
                sha1.as_deref(),
                replaces.as_ref().map(|existing| existing.path.as_str()),
            )),
            FileAction::Remove { .. } | FileAction::MergeServers { .. } => None,
        }
    }

    fn install_action(path: &str, sha1: &str) -> FileAction {
        FileAction::Install {
            path: path.to_string(),
            sha1: Some(sha1.to_string()),
            source: InstallSource::PackFile {
                archive: ArchiveRef::Subject,
            },
            replaces: None,
            disabled: false,
            source_kind: ContentSourceKind::ImportedModpack,
            project_id: None,
            version_id: None,
        }
    }

    fn option(
        layer_id: &str,
        version_id: Option<&str>,
        action: FileAction,
    ) -> PlannedOption {
        PlannedOption {
            layer_id: layer_id.to_string(),
            version_id: version_id.map(str::to_string),
            version_number: None,
            sha1: String::new(),
            actions: vec![action],
            resolution: version_id.map(|version_id| Resolution {
                project_id: "P".to_string(),
                version_id: version_id.to_string(),
                decided_by: ResolutionDecider::Auto,
                inputs_key: "key".to_string(),
            }),
        }
    }

    fn path_conflict() -> PlannedConflict {
        PlannedConflict {
            project_id: None,
            path: "config/c.toml".to_string(),
            title: None,
            options: vec![
                option("l0", None, install_action("config/c.toml", "c0")),
                option("l1", None, install_action("config/c.toml", "c1")),
            ],
            default: Some(0),
        }
    }

    fn project_conflict() -> PlannedConflict {
        PlannedConflict {
            project_id: Some("P".to_string()),
            path: "mods/p.jar".to_string(),
            title: None,
            options: vec![
                option("l0", Some("v1"), install_action("mods/p1.jar", "p1")),
                option("l1", Some("v2"), install_action("mods/p2.jar", "p2")),
            ],
            default: None,
        }
    }

    fn choice(
        project_id: Option<&str>,
        path: &str,
        version_id: Option<&str>,
        layer_id: Option<&str>,
    ) -> ConflictChoice {
        ConflictChoice {
            project_id: project_id.map(str::to_string),
            path: path.to_string(),
            version_id: version_id.map(str::to_string),
            layer_id: layer_id.map(str::to_string),
        }
    }

    fn diff_with(conflicts: Vec<PlannedConflict>) -> Diff {
        Diff {
            conflicts,
            ..Diff::default()
        }
    }

    fn installed_shas(diff: &Diff) -> Vec<&str> {
        diff.actions
            .iter()
            .filter_map(install_of)
            .filter_map(|(_, sha1, _)| sha1)
            .collect()
    }

    #[test]
    fn conflict_choices_arrive_in_camel_case() {
        let choices: Vec<ConflictChoice> =
            serde_json::from_value(serde_json::json!([
                {"projectId": "P", "path": "mods/p.jar", "versionId": "v2"},
                {"projectId": null, "path": "config/c.toml", "layerId": "l1"},
            ]))
            .unwrap();
        let mut diff = diff_with(vec![project_conflict(), path_conflict()]);
        diff.choose(&choices).unwrap();
        assert_eq!(installed_shas(&diff), ["p2", "c1"]);
    }

    #[test]
    fn path_conflicts_default_to_the_lowest_layer() {
        let mut diff = diff_with(vec![path_conflict()]);
        diff.choose(&[]).unwrap();
        assert_eq!(installed_shas(&diff), ["c0"]);
        assert!(diff.conflicts.is_empty());

        let mut diff = diff_with(vec![path_conflict()]);
        assert!(diff.take_defaults().is_empty());
        assert_eq!(installed_shas(&diff), ["c0"]);
    }

    #[test]
    fn path_conflicts_are_chosen_by_layer_id() {
        let mut diff = diff_with(vec![path_conflict()]);
        diff.choose(&[choice(
            None,
            "config/c.toml",
            Some("ignored"),
            Some("l1"),
        )])
        .unwrap();
        assert_eq!(installed_shas(&diff), ["c1"]);

        let mut diff = diff_with(vec![path_conflict()]);
        diff.choose(&[choice(None, "config/other.toml", None, Some("l1"))])
            .unwrap();
        assert_eq!(installed_shas(&diff), ["c0"]);
    }

    #[test]
    fn project_conflicts_are_chosen_by_version_id() {
        let mut diff = diff_with(vec![project_conflict()]);
        diff.choose(&[choice(Some("P"), "anything", Some("v2"), Some("l0"))])
            .unwrap();
        assert_eq!(installed_shas(&diff), ["p2"]);
        assert_eq!(diff.resolutions.len(), 1);
        assert_eq!(diff.resolutions[0].version_id, "v2");
        assert_eq!(diff.resolutions[0].decided_by, ResolutionDecider::User);
    }

    #[test]
    fn undecided_project_conflicts_are_refused_or_kept() {
        for choices in [
            vec![],
            vec![choice(Some("P"), "mods/p.jar", None, Some("l1"))],
            vec![choice(Some("P"), "mods/p.jar", Some("v9"), None)],
            vec![choice(None, "mods/p.jar", Some("v2"), None)],
        ] {
            let mut diff = diff_with(vec![project_conflict()]);
            let error = diff.choose(&choices).unwrap_err();
            assert_eq!(
                crate::error_code(&error),
                "modpack_layer_conflict_unresolved",
                "{choices:?}"
            );
        }

        let mut diff = diff_with(vec![project_conflict(), path_conflict()]);
        let undecided = diff.choose_or_keep(&[]).unwrap();
        assert_eq!(undecided.len(), 1);
        assert_eq!(undecided[0].project_id.as_deref(), Some("P"));
        assert_eq!(installed_shas(&diff), ["c0"]);

        let mut diff = diff_with(vec![project_conflict(), path_conflict()]);
        let undecided = diff.take_defaults();
        assert_eq!(undecided.len(), 1);
        assert_eq!(installed_shas(&diff), ["c0"]);
    }

    #[test]
    fn counts_and_paths_cover_every_action() {
        let existing = Existing {
            path: "mods/old.jar".to_string(),
            sha1: "old".to_string(),
            managed: true,
        };
        let mut replace = install_action("mods/new.jar", "new");
        if let FileAction::Install { replaces, .. } = &mut replace {
            *replaces = Some(existing.clone());
        }
        let diff = Diff {
            actions: vec![
                install_action("mods/a.jar", "a"),
                install_action("mods/b.jar", "b"),
                replace.clone(),
                FileAction::Remove { existing },
                FileAction::MergeServers {
                    path: "config/yosbr/servers.dat".to_string(),
                },
            ],
            ..Diff::default()
        };
        assert_eq!(diff.counts(), (2, 1, 1));
        assert_eq!(replace.paths(), ["mods/new.jar", "mods/old.jar"]);
        assert_eq!(
            diff.actions[4].paths(),
            ["servers.dat"],
            "merging writes the instance's servers.dat"
        );
    }

    #[test]
    fn layers_are_gated_by_link_and_shared_membership() {
        let hosting = InstanceLink::ModrinthHosting {
            server_id: uuid::Uuid::nil(),
            instance_ids: Vec::new(),
            active_instance_id: None,
        };
        let shared_link = InstanceLink::SharedInstance {
            modpack_project_id: None,
            modpack_version_id: None,
        };
        let cases = [
            (InstanceLink::Unmanaged, None, true),
            (modrinth_link("v"), None, true),
            (
                InstanceLink::ImportedModpack {
                    project_id: None,
                    version_id: None,
                    name: None,
                    version_number: None,
                    filename: None,
                },
                None,
                true,
            ),
            (
                InstanceLink::ServerProject {
                    project_id: "p".to_string(),
                },
                None,
                false,
            ),
            (
                InstanceLink::ServerProjectModpack {
                    server_project_id: "s".to_string(),
                    content_project_id: "c".to_string(),
                    content_version_id: "v".to_string(),
                },
                None,
                false,
            ),
            (hosting, None, false),
            (shared_link.clone(), Some(SharedInstanceRole::Owner), true),
            (shared_link.clone(), Some(SharedInstanceRole::Member), false),
            (shared_link, None, false),
            (
                InstanceLink::Unmanaged,
                Some(SharedInstanceRole::Member),
                false,
            ),
            (modrinth_link("v"), Some(SharedInstanceRole::Member), false),
            (modrinth_link("v"), Some(SharedInstanceRole::Owner), true),
        ];
        for (link, role, allowed) in cases {
            let mut metadata = metadata(link.clone(), ModLoader::Fabric, None);
            metadata.shared_instance = role.map(shared);
            let result = ensure_layers_allowed(&metadata);
            if allowed {
                assert!(result.is_ok(), "{link:?} {role:?}");
            } else {
                assert_eq!(
                    crate::error_code(&result.unwrap_err()),
                    "modpack_layer_not_allowed",
                    "{link:?} {role:?}"
                );
            }
        }

        let mut quarantined =
            metadata(InstanceLink::Unmanaged, ModLoader::Fabric, None);
        quarantined.content_locked = true;
        let error = ensure_layers_allowed(&quarantined).unwrap_err();
        assert_ne!(crate::error_code(&error), "modpack_layer_not_allowed");
    }

    fn requirements(
        dependencies: &[(PackDependency, &str)],
    ) -> PackRequirements {
        PackRequirements::of(
            &dependencies
                .iter()
                .map(|(dependency, value)| (*dependency, value.to_string()))
                .collect(),
        )
    }

    #[test]
    fn pack_requirements_come_from_dependencies() {
        let fabric = requirements(&[
            (PackDependency::Minecraft, GAME_VERSION),
            (PackDependency::FabricLoader, "0.16.10"),
        ]);
        assert_eq!(fabric.game_version.as_deref(), Some(GAME_VERSION));
        assert_eq!(fabric.loader, ModLoader::Fabric);
        assert_eq!(fabric.loader_version.as_deref(), Some("0.16.10"));

        let vanilla = requirements(&[(PackDependency::Minecraft, "1.20.1")]);
        assert_eq!(vanilla.loader, ModLoader::Vanilla);
        assert_eq!(vanilla.loader_version, None);
    }

    #[test]
    fn incompatible_packs_name_the_mismatch() {
        let fabric_instance = metadata(
            InstanceLink::Unmanaged,
            ModLoader::Fabric,
            Some("0.16.9"),
        );
        let quilt_instance =
            metadata(InstanceLink::Unmanaged, ModLoader::Quilt, None);

        let other_game = requirements(&[
            (PackDependency::Minecraft, "1.20.1"),
            (PackDependency::FabricLoader, "0.16.9"),
        ])
        .incompatibility(&fabric_instance)
        .unwrap();
        assert!(matches!(other_game.reason, IncompatibleReason::GameVersion));
        assert_eq!(other_game.expected, GAME_VERSION);
        assert_eq!(other_game.found, "1.20.1");

        let forge = requirements(&[
            (PackDependency::Minecraft, GAME_VERSION),
            (PackDependency::Forge, "52.0.0"),
        ])
        .incompatibility(&fabric_instance)
        .unwrap();
        assert!(matches!(forge.reason, IncompatibleReason::Loader));
        assert_eq!(forge.expected, "fabric");
        assert_eq!(forge.found, "forge");

        let fabric_pack = requirements(&[
            (PackDependency::Minecraft, GAME_VERSION),
            (PackDependency::FabricLoader, "0.16.9"),
        ]);
        assert!(fabric_pack.incompatibility(&fabric_instance).is_none());
        assert!(fabric_pack.incompatibility(&quilt_instance).is_none());

        let quilt_pack = requirements(&[(PackDependency::QuiltLoader, "0.26")]);
        assert!(quilt_pack.incompatibility(&fabric_instance).is_some());
        assert!(
            requirements(&[])
                .incompatibility(&fabric_instance)
                .is_none()
        );
    }

    #[test]
    fn the_highest_loader_version_wins() {
        let instance = metadata(
            InstanceLink::Unmanaged,
            ModLoader::Fabric,
            Some("0.16.9"),
        );
        let pack =
            |version| requirements(&[(PackDependency::FabricLoader, version)]);
        assert_eq!(
            pack("0.16.10").newer_loader_version(&instance).as_deref(),
            Some("0.16.10")
        );
        assert_eq!(pack("0.16.9").newer_loader_version(&instance), None);
        assert_eq!(pack("0.15.11").newer_loader_version(&instance), None);

        let unversioned =
            metadata(InstanceLink::Unmanaged, ModLoader::Fabric, None);
        assert_eq!(
            pack("0.15.0").newer_loader_version(&unversioned).as_deref(),
            Some("0.15.0")
        );
        let quilt = metadata(InstanceLink::Unmanaged, ModLoader::Quilt, None);
        assert_eq!(pack("0.16.10").newer_loader_version(&quilt), None);
    }

    #[test]
    fn the_fingerprint_follows_what_a_plan_depends_on() {
        let dir = tempfile::tempdir().unwrap();
        let state = || {
            let (base, files) = base_layer();
            instance_state(
                dir.path(),
                PackSide::Client,
                vec![
                    (base, files),
                    (
                        layer("l1", 1, LayerSourceType::Local),
                        vec![
                            override_file("config/a.toml", "a"),
                            override_file("config/b.toml", "b"),
                        ],
                    ),
                ],
                vec![installed("mods/base.jar", "base1", None, None)],
            )
        };
        let original = state().fingerprint();
        assert_eq!(state().fingerprint(), original);

        let mut reordered = state();
        reordered.declared.get_mut("l1").unwrap().reverse();
        assert_eq!(reordered.fingerprint(), original);

        let mut edited_install = state();
        edited_install.installed.clear();
        assert_eq!(edited_install.fingerprint(), original);

        let changes: Vec<Box<dyn Fn(&mut InstanceState)>> = vec![
            Box::new(|state| {
                state.metadata.applied_content_set.loader_version =
                    Some("0.17.0".to_string());
            }),
            Box::new(|state| {
                state.metadata.link = modrinth_link("other");
            }),
            Box::new(|state| state.layers[1].position = 2),
            Box::new(|state| {
                state.layers[0].modrinth_version_id = Some("new".to_string());
            }),
            Box::new(|state| state.layers[0].declarations_complete = false),
            Box::new(|state| {
                state
                    .declared
                    .get_mut("l1")
                    .unwrap()
                    .push(override_file("config/c.toml", "c"));
            }),
            Box::new(|state| {
                state.resolutions.insert(
                    "P".to_string(),
                    Resolution {
                        project_id: "P".to_string(),
                        version_id: "v".to_string(),
                        decided_by: ResolutionDecider::Auto,
                        inputs_key: "k".to_string(),
                    },
                );
            }),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut changed = state();
            change(&mut changed);
            assert_ne!(changed.fingerprint(), original, "change {index}");
        }
    }

    #[test]
    fn disabled_suffixes_are_stripped() {
        assert_eq!(canonical("mods/a.jar.disabled"), "mods/a.jar");
        assert_eq!(canonical("mods/a.jar"), "mods/a.jar");
        assert_eq!(canonical("mods/.disabled.jar"), "mods/.disabled.jar");
    }

    #[test]
    fn layer_source_kinds_match_pack_installs() {
        assert_eq!(
            layer_source_kind(LayerSourceType::Modrinth),
            ContentSourceKind::ModrinthModpack
        );
        assert_eq!(
            layer_source_kind(LayerSourceType::Local),
            ContentSourceKind::ImportedModpack
        );
        assert_eq!(
            layer_source_kind(LayerSourceType::File),
            ContentSourceKind::ImportedModpack
        );
    }

    fn view<'a>(
        id: &'a str,
        position: u32,
        files: &'a [DeclaredFile],
    ) -> LayerView<'a> {
        LayerView {
            id,
            position,
            source_type: Some(LayerSourceType::Modrinth),
            modrinth_version_id: None,
            local: None,
            source_kind: ContentSourceKind::ModrinthModpack,
            is_subject: false,
            files,
        }
    }

    #[test]
    fn content_is_keyed_by_project_and_the_rest_by_path() {
        assert_eq!(
            key_of(&content("mods/a.jar", "a", "A", "va")),
            Key::Project("A".to_string())
        );
        assert_eq!(
            key_of(&override_file("mods/a.jar", "a")),
            Key::Path("mods/a.jar".to_string())
        );
        let unknown =
            crate::api::instance::modpack_layers::test_support::declared(
                "mods/x.jar",
                DeclaredFileKind::Content,
                "x",
                None,
                None,
            );
        assert_eq!(key_of(&unknown), Key::Path("mods/x.jar".to_string()));
    }

    #[test]
    fn identical_declarations_collapse_to_the_lowest_layer() {
        let low = [content("mods/a.jar", "ABC", "A", "va")];
        let high = [content("mods/a-copy.jar", "abc", "A", "va")];
        let other = [content("mods/a-2.jar", "def", "A", "vb")];
        let views = [
            view("low", 0, &low),
            view("high", 1, &high),
            view("other", 2, &other),
        ];
        let layers = views.iter().collect::<Vec<_>>();
        let found = candidates(&layers, &Key::Project("A".to_string()));
        assert_eq!(found.len(), 3);
        let groups = distinct(&found);
        assert_eq!(
            groups
                .iter()
                .map(|candidate| candidate.layer.id)
                .collect::<Vec<_>>(),
            ["low", "other"]
        );
    }

    #[test]
    fn inputs_keys_change_only_with_their_inputs() {
        let a = [content("mods/a.jar", "AAA", "P", "v1")];
        let b = [content("mods/b.jar", "bbb", "P", "v2")];
        let views = [view("a", 0, &a), view("b", 1, &b)];
        let candidate = |index: usize| Candidate {
            layer: &views[index],
            file: &views[index].files[0],
        };
        let forward = [candidate(0), candidate(1)];
        let backward = [candidate(1), candidate(0)];
        let key = |groups: &[Candidate<'_>], channel, pinned: &[String]| {
            inputs_key(
                "P",
                GAME_VERSION,
                ModLoader::Fabric,
                channel,
                groups,
                pinned,
            )
        };
        let base = key(&forward, ReleaseChannel::Release, &[]);
        assert_eq!(key(&backward, ReleaseChannel::Release, &[]), base);
        assert_ne!(key(&forward, ReleaseChannel::Beta, &[]), base);
        assert_ne!(
            key(&forward, ReleaseChannel::Release, &["v1".to_string()]),
            base
        );
        assert_ne!(key(&forward[..1], ReleaseChannel::Release, &[]), base);
        assert_ne!(
            inputs_key(
                "P",
                "1.20.1",
                ModLoader::Fabric,
                ReleaseChannel::Release,
                &forward,
                &[]
            ),
            base
        );
        assert_ne!(
            inputs_key(
                "P",
                GAME_VERSION,
                ModLoader::Quilt,
                ReleaseChannel::Release,
                &forward,
                &[]
            ),
            base
        );
    }

    fn version_with_dependencies(
        id: &str,
        project_id: &str,
        dependencies: &[(&str, Option<&str>)],
    ) -> Version {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "project_id": project_id,
            "author_id": "author",
            "featured": false,
            "name": id,
            "version_number": id,
            "changelog_url": null,
            "date_published": "2024-01-01T00:00:00Z",
            "downloads": 0,
            "version_type": "release",
            "files": [],
            "dependencies": dependencies
                .iter()
                .map(|(project, version)| serde_json::json!({
                    "project_id": project,
                    "version_id": version,
                    "file_name": null,
                    "dependency_type": "required",
                }))
                .collect::<Vec<_>>(),
            "game_versions": [GAME_VERSION],
            "loaders": ["fabric"],
        }))
        .unwrap()
    }

    #[test]
    fn pins_come_from_other_projects_dependencies() {
        let colliding = [content("mods/p.jar", "p1", "P", "p-own")];
        let views = [view("l", 0, &colliding)];
        let groups = [Candidate {
            layer: &views[0],
            file: &views[0].files[0],
        }];
        let versions = [
            version_with_dependencies(
                "x1",
                "X",
                &[("P", Some("p-pinned")), ("Q", Some("q1"))],
            ),
            version_with_dependencies(
                "y1",
                "Y",
                &[("P", Some("p-pinned")), ("P", None)],
            ),
            version_with_dependencies(
                "p-own",
                "P",
                &[("P", Some("p-ignored-own"))],
            ),
            version_with_dependencies(
                "p-other",
                "P",
                &[("P", Some("p-ignored-self"))],
            ),
        ]
        .into_iter()
        .map(|version| (version.id.clone(), version))
        .collect::<HashMap<_, _>>();
        assert_eq!(pinned_versions("P", &versions, &groups), ["p-pinned"]);
        assert!(pinned_versions("Z", &versions, &groups).is_empty());
    }

    #[tokio::test]
    async fn imports_add_the_files_the_new_layer_declares() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![base_layer()],
            vec![installed(
                "mods/base.jar",
                "base1",
                Some("BASE"),
                Some("vbase"),
            )],
        );
        let after = [
            content("mods/new.jar", "NEW1", "NEW", "vnew"),
            override_file("config/new.toml", "cfg1"),
        ];
        let diff = diff(
            &instance,
            &subject(1, &[], Some(&after), ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert!(diff.conflicts.is_empty());
        assert_eq!(diff.counts(), (2, 0, 0));
        let installs = diff
            .actions
            .iter()
            .filter_map(install_of)
            .collect::<Vec<_>>();
        assert!(installs.contains(&("config/new.toml", Some("cfg1"), None)));
        assert!(installs.contains(&("mods/new.jar", Some("new1"), None)));
        for action in &diff.actions {
            assert!(matches!(
                action,
                FileAction::Install {
                    source: InstallSource::PackFile {
                        archive: ArchiveRef::Subject
                    },
                    source_kind: ContentSourceKind::ImportedModpack,
                    disabled: false,
                    ..
                }
            ));
        }
    }

    #[tokio::test]
    async fn updates_replace_changed_remove_dropped_and_keep_edited_files() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(instance_dir.path().join("config")).unwrap();
        std::fs::write(
            instance_dir.path().join("config/edited.toml"),
            "user edit",
        )
        .unwrap();
        std::fs::write(instance_dir.path().join("config/same.toml"), "same v1")
            .unwrap();
        let same_v1 = sha1_of("same v1");
        let before = [
            content("mods/a.jar", "a1", "A", "va1"),
            content("mods/gone.jar", "g1", "G", "vg"),
            content("mods/kept.jar", "pack", "K", "vk1"),
            override_file("config/edited.toml", &sha1_of("original")),
            override_file("config/same.toml", &same_v1),
        ];
        let after = [
            content("mods/a-2.jar", "a2", "A", "va2"),
            content("mods/kept-2.jar", "pack2", "K", "vk2"),
            override_file("config/edited.toml", "v2"),
            override_file("config/same.toml", "s2"),
        ];
        let mut subject_layer = layer("subject", 1, LayerSourceType::Local);
        subject_layer.local_modpack_id = Some("pack".to_string());
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![base_layer(), (subject_layer, before.to_vec())],
            vec![
                installed(
                    "mods/base.jar",
                    "base1",
                    Some("BASE"),
                    Some("vbase"),
                ),
                installed("mods/a.jar", "a1", Some("A"), Some("va1")),
                installed("mods/gone.jar", "g1", Some("G"), Some("vg")),
                installed("mods/kept.jar", "user", Some("K"), Some("vk-user")),
            ],
        );
        let diff = diff(
            &instance,
            &subject(1, &before, Some(&after), ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert!(diff.conflicts.is_empty());
        assert_eq!(diff.counts(), (0, 2, 1));
        let installs = diff
            .actions
            .iter()
            .filter_map(install_of)
            .collect::<Vec<_>>();
        assert!(installs.contains(&(
            "mods/a-2.jar",
            Some("a2"),
            Some("mods/a.jar")
        )));
        assert!(installs.contains(&(
            "config/same.toml",
            Some("s2"),
            Some("config/same.toml")
        )));
        assert!(diff.actions.iter().any(|action| matches!(
            action,
            FileAction::Remove { existing } if existing.path == "mods/gone.jar" && existing.managed
        )));
        assert!(diff.actions.iter().any(|action| matches!(
            action,
            FileAction::Install { replaces: Some(existing), .. }
                if existing.path == "config/same.toml" && !existing.managed
        )));
        assert!(
            !diff
                .actions
                .iter()
                .flat_map(FileAction::paths)
                .any(|path| path == "config/edited.toml"
                    || path.starts_with("mods/kept")),
            "edited files are kept as overrides: {:?}",
            diff.actions
        );
    }

    #[tokio::test]
    async fn identical_declarations_do_not_conflict() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let (base, mut files) = base_layer();
        files.push(override_file("config/shared.toml", "same"));
        files.push(content("mods/lib.jar", "lib1", "LIB", "vlib"));
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![(base, files)],
            vec![installed("mods/lib.jar", "lib1", Some("LIB"), Some("vlib"))],
        );
        let after = [
            override_file("config/shared.toml", "SAME"),
            content("mods/lib-copy.jar", "LIB1", "LIB", "vlib"),
        ];
        let diff = diff(
            &instance,
            &subject(1, &[], Some(&after), ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert!(diff.conflicts.is_empty());
        assert!(diff.auto_resolved.is_empty());
        assert_eq!(diff.actions.len(), 1, "{:?}", diff.actions);
        assert!(matches!(
            &diff.actions[0],
            FileAction::Install {
                path,
                source: InstallSource::PackFile {
                    archive: ArchiveRef::Modrinth { version_id }
                },
                replaces: None,
                ..
            } if path == "config/shared.toml" && version_id == "l0-version"
        ));
    }

    #[tokio::test]
    async fn path_conflicts_with_the_new_layer_are_asked_lowest_first() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let (base, mut files) = base_layer();
        files.push(override_file("config/c.toml", "c0"));
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![(base, files)],
            Vec::new(),
        );
        let after = [override_file("config/c.toml", "c1")];
        let planned = diff(
            &instance,
            &subject(1, &[], Some(&after), ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert!(planned.actions.is_empty());
        assert_eq!(planned.conflicts.len(), 1);
        let conflict = &planned.conflicts[0];
        assert_eq!(conflict.project_id, None);
        assert_eq!(conflict.path, "config/c.toml");
        assert_eq!(conflict.default, Some(0));
        assert_eq!(
            conflict
                .options
                .iter()
                .map(|option| option.layer_id.as_str())
                .collect::<Vec<_>>(),
            ["l0", "subject"]
        );

        let mut defaulted = planned.clone();
        defaulted.choose(&[]).unwrap();
        assert_eq!(installed_shas(&defaulted), ["c0"]);
        let mut chosen = planned;
        chosen
            .choose(&[choice(None, "config/c.toml", None, Some("subject"))])
            .unwrap();
        assert_eq!(installed_shas(&chosen), ["c1"]);
    }

    #[tokio::test]
    async fn removing_a_layer_falls_back_to_the_lowest_remaining_one() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(instance_dir.path().join("config")).unwrap();
        std::fs::write(instance_dir.path().join("config/c.toml"), "from l1")
            .unwrap();
        let (base, mut files) = base_layer();
        files.push(override_file("config/c.toml", "c0"));
        let mut top = layer("l2", 2, LayerSourceType::Local);
        top.local_modpack_id = Some("pack".to_string());
        top.local_revision = Some(3);
        let before = [override_file("config/c.toml", &sha1_of("from l1"))];
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![
                (base, files),
                (layer("subject", 1, LayerSourceType::File), before.to_vec()),
                (top, vec![override_file("config/c.toml", "c2")]),
            ],
            Vec::new(),
        );
        let diff = diff(
            &instance,
            &subject(1, &before, None, ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert!(diff.conflicts.is_empty());
        assert_eq!(
            diff.actions
                .iter()
                .filter_map(install_of)
                .collect::<Vec<_>>(),
            [("config/c.toml", Some("c0"), Some("config/c.toml"))]
        );
    }

    #[tokio::test]
    async fn a_removed_layer_takes_its_unique_files() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let before = [content("mods/only.jar", "o1", "O", "vo")];
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Client,
            vec![
                base_layer(),
                (layer("subject", 1, LayerSourceType::File), before.to_vec()),
            ],
            vec![installed("mods/only.jar", "o1", Some("O"), Some("vo"))],
        );
        let diff = diff(
            &instance,
            &subject(1, &before, None, ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        assert_eq!(diff.counts(), (0, 0, 1));
    }

    #[tokio::test]
    async fn server_lists_are_merged_ignored_or_installed() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let after = [
            override_file("servers.dat", "srv"),
            override_file("config/yosbr/servers.dat", "srv2"),
        ];
        let planned = |side, servers| {
            let instance = instance_state(
                instance_dir.path(),
                side,
                vec![base_layer()],
                Vec::new(),
            );
            let state = &state;
            let after = &after;
            async move {
                diff(&instance, &subject(1, &[], Some(after), servers), state)
                    .await
                    .unwrap()
            }
        };

        let merged = planned(PackSide::Client, ServersHandling::Merge).await;
        assert!(merged.conflicts.is_empty());
        assert_eq!(merged.actions.len(), 1, "{:?}", merged.actions);
        assert!(matches!(
            &merged.actions[0],
            FileAction::MergeServers { path } if path == "servers.dat"
        ));

        let ignored = planned(PackSide::Client, ServersHandling::Ignore).await;
        assert!(ignored.actions.is_empty(), "{:?}", ignored.actions);
        let ignored = planned(PackSide::Server, ServersHandling::Ignore).await;
        assert!(ignored.actions.is_empty(), "{:?}", ignored.actions);

        let server = planned(PackSide::Server, ServersHandling::Merge).await;
        let mut paths = server
            .actions
            .iter()
            .filter_map(install_of)
            .map(|(path, _, _)| path)
            .collect::<Vec<_>>();
        paths.sort_unstable();
        assert_eq!(paths, ["config/yosbr/servers.dat", "servers.dat"]);
    }

    #[tokio::test]
    async fn servers_install_client_only_content_disabled() {
        let store = tempfile::tempdir().unwrap();
        let state = State::for_tests(store.path()).await;
        let instance_dir = tempfile::tempdir().unwrap();
        let mut client_only = content("mods/zoom.jar", "z1", "Z", "vz");
        client_only.side_unsupported = true;
        let after = [client_only, content("mods/lithium.jar", "l1", "L", "vl")];
        let instance = instance_state(
            instance_dir.path(),
            PackSide::Server,
            vec![base_layer()],
            Vec::new(),
        );
        let diff = diff(
            &instance,
            &subject(1, &[], Some(&after), ServersHandling::Merge),
            &state,
        )
        .await
        .unwrap();
        for action in &diff.actions {
            let FileAction::Install { path, disabled, .. } = action else {
                panic!("unexpected {action:?}");
            };
            assert_eq!(*disabled, path == "mods/zoom.jar", "{path}");
        }
        assert_eq!(diff.actions.len(), 2);
    }
}
