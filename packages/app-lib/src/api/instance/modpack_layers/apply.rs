//! Applies planned layer changes to an instance's files and records them.

use super::declarations::fetch_modrinth_pack;
use super::plan::{
    ArchiveRef, Diff, Existing, FileAction, InstallSource, LayerImport,
    canonical, hash_file, hash_instance_file,
};
use super::storage::{self, ModpackLayer};
use crate::State;
use crate::install::{
    DisabledClientOnlyContent, InstallPhaseDetails, InstallPhaseId,
    InstallProgress, InstallProgressReporter,
};
use crate::pack::install_from::{PackFileHash, PackFormat};
use crate::pack::install_mrpack::{
    MrpackZipReader, PackSide, ParsedPack, read_pack,
};
use crate::state::instances::adapters::sqlite::content_rows;
use crate::state::instances::commands::{
    ContentOrigin, InstallContent, install_stored_file, remove_project,
};
use crate::state::{
    AppliedContentSetPatch, CachedEntry, ContentSourceKind, EditInstance,
    InstanceLink, ProjectType,
};
use crate::util::fetch::{
    DownloadMeta, DownloadReason, DownloadedFile, fetch_content_file,
};
use futures::StreamExt;
use std::collections::HashMap;
use std::path::Path;

/// Concurrent downloads while applying a layer change.
const LAYER_DOWNLOAD_CONCURRENCY: usize = 4;

/// The pack archive of the layer being imported or updated.
pub(crate) struct SubjectArchive<'a> {
    pub reader: &'a mut MrpackZipReader,
    pub pack: &'a PackFormat,
}

/// Archives of other layers, read when one of their files is restored.
struct OtherArchives {
    packs: HashMap<String, ParsedPack>,
}

impl OtherArchives {
    /// The archive of another layer; `None` for the subject's archive.
    async fn get(
        &mut self,
        archive: &ArchiveRef,
        side: PackSide,
        state: &State,
    ) -> crate::Result<Option<&mut ParsedPack>> {
        let key = match archive {
            ArchiveRef::Subject => return Ok(None),
            ArchiveRef::Modrinth { version_id } => {
                format!("modrinth:{version_id}")
            }
            ArchiveRef::Local {
                local_modpack_id,
                revision,
            } => format!("local:{local_modpack_id}:{revision}"),
        };
        if !self.packs.contains_key(&key) {
            let file = match archive {
                ArchiveRef::Modrinth { version_id } => {
                    fetch_modrinth_pack(version_id, state).await?.1
                }
                ArchiveRef::Local {
                    local_modpack_id,
                    revision,
                } => {
                    crate::api::instance::local_modpacks::revision_archive(
                        local_modpack_id,
                        Some(*revision),
                        state,
                    )
                    .await?
                    .archive
                }
                ArchiveRef::Subject => return Ok(None),
            };
            let parsed = read_pack(&file, side).await?;
            self.packs.insert(key.clone(), parsed);
        }
        self.packs.get_mut(&key).map(Some).ok_or_else(|| {
            crate::ErrorKind::InputError(
                "modpack layer archive missing".to_string(),
            )
            .into()
        })
    }
}

/// What an install action downloads.
struct Download {
    action: usize,
    urls: Vec<String>,
    sha512: Option<String>,
    size: Option<u64>,
    origin: Option<(String, String)>,
}

/// Applies file actions. Every action is checked against the instance
/// before anything changes; a file that changed since planning fails the
/// whole change with `modpack_plan_expired`.
pub(crate) async fn apply_actions(
    instance_id: &str,
    actions: &[FileAction],
    mut subject: Option<SubjectArchive<'_>>,
    dependent_on: Option<&str>,
    reporter: &InstallProgressReporter,
    details: &InstallPhaseDetails,
    state: &State,
) -> crate::Result<Vec<DisabledClientOnlyContent>> {
    let instance = crate::state::get_instance(instance_id, &state.pool)
        .await?
        .ok_or_else(|| {
            crate::ErrorKind::InputError("unknown instance".to_string())
        })?;
    let side = PackSide::of(instance.instance.kind);
    let full_path = crate::api::instance::get_full_path(instance_id).await?;
    verify_expectations(instance_id, &full_path, actions, state).await?;

    let mut others = OtherArchives {
        packs: HashMap::new(),
    };
    let mut downloads = Vec::new();
    for (index, action) in actions.iter().enumerate() {
        let FileAction::Install {
            path, source, sha1, ..
        } = action
        else {
            continue;
        };
        let download = match source {
            InstallSource::PackFile { archive } => {
                let pack = match archive {
                    ArchiveRef::Subject => {
                        subject.as_ref().map(|subject| subject.pack)
                    }
                    ArchiveRef::Modrinth { .. } | ArchiveRef::Local { .. } => {
                        others
                            .get(archive, side, state)
                            .await?
                            .map(|parsed| &parsed.pack)
                    }
                };
                pack.and_then(|pack| {
                    pack.files.iter().find(|file| file.path.as_str() == path)
                })
                .map(|file| Download {
                    action: index,
                    urls: file.downloads.clone(),
                    sha512: file.hashes.get(&PackFileHash::Sha512).cloned(),
                    size: Some(u64::from(file.file_size)),
                    origin: None,
                })
            }
            InstallSource::Version {
                project_id,
                version_id,
            } => {
                let version = CachedEntry::get_version(
                    version_id,
                    None,
                    &state.pool,
                    &state.api_semaphore,
                )
                .await?
                .ok_or_else(|| {
                    crate::ErrorKind::InputError(format!(
                        "version {version_id} of project {project_id} not found"
                    ))
                })?;
                let expected = sha1.as_deref().and_then(|sha1| {
                    version.files.iter().find(|file| {
                        file.hashes
                            .get("sha1")
                            .is_some_and(|hash| hash.eq_ignore_ascii_case(sha1))
                    })
                });
                let primary = expected
                    .or_else(|| version.files.iter().find(|file| file.primary))
                    .or_else(|| version.files.first())
                    .ok_or_else(|| {
                        crate::ErrorKind::InputError(format!(
                            "version {version_id} has no files"
                        ))
                    })?;
                Some(Download {
                    action: index,
                    urls: vec![primary.url.clone()],
                    sha512: primary.hashes.get("sha512").cloned(),
                    size: Some(u64::from(primary.size)),
                    origin: Some((project_id.clone(), version_id.clone())),
                })
            }
        };
        downloads.extend(download);
    }

    let download_meta = DownloadMeta {
        reason: DownloadReason::Modpack,
        game_version: instance.applied_content_set.game_version.clone(),
        loader: instance.applied_content_set.loader.as_str().to_string(),
        dependent_on: dependent_on.map(str::to_string),
    };
    let total = actions.len() as u64;
    reporter
        .update(
            InstallPhaseId::DownloadingContent,
            Some(InstallProgress {
                current: 0,
                total,
                secondary: None,
            }),
            details.clone(),
        )
        .await?;
    let mut downloaded =
        HashMap::<usize, (DownloadedFile, Option<(String, String)>)>::new();
    {
        let download_meta = &download_meta;
        let mut stream = futures::stream::iter(downloads)
            .map(|download| async move {
                let urls = download
                    .urls
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                let file = fetch_content_file(
                    state,
                    &urls,
                    download.sha512.as_deref(),
                    download.size,
                    Some(download_meta),
                    None,
                )
                .await?;
                Ok::<_, crate::Error>((download.action, file, download.origin))
            })
            .buffer_unordered(LAYER_DOWNLOAD_CONCURRENCY);
        while let Some(result) = stream.next().await {
            let (action, file, origin) = result?;
            downloaded.insert(action, (file, origin));
            reporter
                .update(
                    InstallPhaseId::DownloadingContent,
                    Some(InstallProgress {
                        current: downloaded.len() as u64,
                        total,
                        secondary: None,
                    }),
                    details.clone(),
                )
                .await?;
        }
    }

    let mut disabled_client_only = Vec::new();
    for (index, action) in actions.iter().enumerate() {
        match action {
            FileAction::Install {
                path,
                source,
                replaces,
                disabled,
                source_kind,
                project_id,
                version_id,
                sha1,
            } => {
                let install = InstallTarget {
                    instance_id,
                    instance_path: &instance.instance.path,
                    path,
                    sha1: sha1.as_deref(),
                    replaces: replaces.as_ref(),
                    disabled: *disabled,
                    source_kind: *source_kind,
                };
                match downloaded.remove(&index) {
                    Some((file, origin)) => {
                        let origin = origin.or_else(|| {
                            Some((project_id.clone()?, version_id.clone()?))
                        });
                        install
                            .install_downloaded(&file, origin.as_ref(), state)
                            .await?;
                    }
                    None => {
                        let reader = match source {
                            InstallSource::PackFile {
                                archive: ArchiveRef::Subject,
                            } => subject
                                .as_mut()
                                .map(|subject| &mut *subject.reader),
                            InstallSource::PackFile {
                                archive:
                                    archive @ (ArchiveRef::Modrinth { .. }
                                    | ArchiveRef::Local { .. }),
                            } => others
                                .get(archive, side, state)
                                .await?
                                .map(|parsed| &mut parsed.reader),
                            InstallSource::Version { .. } => None,
                        };
                        let Some(reader) = reader else {
                            return Err(crate::ErrorKind::InputError(format!(
                                "no source for modpack layer file {path}"
                            ))
                            .into());
                        };
                        install.install_override(reader, side, state).await?;
                    }
                }
                if *disabled {
                    disabled_client_only.push(DisabledClientOnlyContent {
                        path: canonical(path).to_string(),
                        project_id: project_id.clone(),
                        name: None,
                    });
                }
                if let Some(replaces) = replaces
                    && !replaces.managed
                    && replaces.path != *path
                {
                    remove_unmanaged(&full_path, &replaces.path).await?;
                }
            }
            FileAction::Remove { existing } => {
                if existing.managed {
                    remove_project(instance_id, &existing.path, state).await?;
                } else {
                    remove_unmanaged(&full_path, &existing.path).await?;
                }
            }
            FileAction::MergeServers { path } => {
                let Some(subject) = subject.as_mut() else {
                    continue;
                };
                let entry = crate::pack::install_mrpack::side_override_entries(
                    subject.reader,
                    side,
                )
                .into_iter()
                .rfind(|entry| entry.relative_path == *path);
                if let Some(entry) = entry {
                    let bytes =
                        subject.reader.read_entry_to_bytes(entry.index).await?;
                    crate::api::instance::synced_servers::merge_modpack_servers(
                        instance_id,
                        bytes,
                    )
                    .await?;
                }
            }
        }
        reporter
            .update(
                InstallPhaseId::ExtractingOverrides,
                Some(InstallProgress {
                    current: index as u64 + 1,
                    total,
                    secondary: None,
                }),
                details.clone(),
            )
            .await?;
    }

    Ok(disabled_client_only)
}

/// Where and how one file is installed.
struct InstallTarget<'a> {
    instance_id: &'a str,
    instance_path: &'a str,
    path: &'a str,
    /// Hash the installed bytes must have, when known.
    sha1: Option<&'a str>,
    replaces: Option<&'a Existing>,
    disabled: bool,
    source_kind: ContentSourceKind,
}

impl InstallTarget<'_> {
    fn previous_path(&self) -> Option<&str> {
        self.replaces
            .filter(|replaces| replaces.managed)
            .map(|replaces| replaces.path.as_str())
    }

    /// Fails unless `actual` is the hash the plan expects for this file.
    fn check_sha1(&self, actual: Option<&str>) -> crate::Result<()> {
        let Some(expected) = self.sha1 else {
            return Ok(());
        };
        let actual = actual.unwrap_or_default();
        if actual.eq_ignore_ascii_case(expected) {
            return Ok(());
        }
        tracing::warn!(
            path = %self.path,
            expected,
            actual,
            error_kind = "hash_error",
            "modpack layer file hash mismatch."
        );
        Err(crate::ErrorKind::HashError(
            expected.to_string(),
            actual.to_string(),
        )
        .into())
    }

    async fn install_downloaded(
        &self,
        file: &DownloadedFile,
        origin: Option<&(String, String)>,
        state: &State,
    ) -> crate::Result<()> {
        if self.sha1.is_some() {
            let actual = hash_file(file.path().to_path_buf()).await?;
            self.check_sha1(actual.as_deref())?;
        }
        if crate::state::content_store::is_managed_content_path(self.path) {
            let project_type = project_type(self.path)?;
            let stored_file = file.store_file(&state.content_store).await?;
            install_stored_file(
                self.instance_id,
                InstallContent {
                    requested_path: self.path,
                    stored_file: &stored_file,
                    project_type,
                    source_kind: self.source_kind,
                    origin: origin.map(|(project_id, version_id)| {
                        ContentOrigin {
                            project_id,
                            version_id,
                        }
                    }),
                    enabled_override: self.disabled.then_some(false),
                    previous_path: self.previous_path(),
                },
                state,
            )
            .await?;
        } else {
            let destination = state
                .content_store
                .instance_path(self.instance_path, self.path)
                .await?;
            file.copy_to(&destination, &state.io_semaphore).await?;
        }
        Ok(())
    }

    /// Extracts the override at this path, the way a full pack install does.
    async fn install_override(
        &self,
        reader: &mut MrpackZipReader,
        side: PackSide,
        state: &State,
    ) -> crate::Result<()> {
        let entry =
            crate::pack::install_mrpack::side_override_entries(reader, side)
                .into_iter()
                .rfind(|entry| entry.relative_path == self.path)
                .ok_or_else(|| {
                    crate::ErrorKind::InputError(format!(
                        "modpack has no file {}",
                        self.path
                    ))
                })?;
        if self.sha1.is_some() {
            let (_, actual) = reader.hash_entry(entry.index, None).await?;
            self.check_sha1(Some(&actual))?;
        }
        let managed =
            crate::state::content_store::is_managed_content_path(self.path);
        let temporary = if managed {
            let (file, path) = state.content_store.temporary().await?;
            drop(file);
            Some(path)
        } else {
            None
        };
        let target = match &temporary {
            Some(path) => path.to_path_buf(),
            None => {
                state
                    .content_store
                    .instance_path(self.instance_path, self.path)
                    .await?
            }
        };
        let (size, hash) = reader
            .extract_entry(entry.index, &target, &state.io_semaphore, None)
            .await?;
        let modified_at_ns = crate::state::file_modified_at_ns(
            &crate::util::io::metadata(&target).await?,
        )?;
        {
            let _permit = state.installs.db_semaphore.acquire().await?;
            crate::state::cache_file_hash_metadata(
                self.instance_path,
                self.path,
                size,
                modified_at_ns,
                hash,
                ProjectType::get_from_parent_folder(self.path),
                None,
                &state.pool,
            )
            .await?;
        }
        if managed {
            let project_type = project_type(self.path)?;
            let stored_file = state.content_store.store_file(&target).await?;
            install_stored_file(
                self.instance_id,
                InstallContent {
                    requested_path: self.path,
                    stored_file: &stored_file,
                    project_type,
                    source_kind: self.source_kind,
                    origin: None,
                    enabled_override: self.disabled.then_some(false),
                    previous_path: self.previous_path(),
                },
                state,
            )
            .await?;
        }
        Ok(())
    }
}

fn project_type(path: &str) -> crate::Result<ProjectType> {
    ProjectType::get_from_parent_folder(path).ok_or_else(|| {
        crate::ErrorKind::InputError("unsupported content path".to_string())
            .into()
    })
}

async fn remove_unmanaged(
    full_path: &Path,
    relative_path: &str,
) -> crate::Result<()> {
    let path = full_path.join(relative_path);
    match tokio::fs::remove_file(&path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(crate::util::io::IOError::with_path(error, &path).into())
        }
    }
}

/// Fails with `modpack_plan_expired` when a file an action touches is no
/// longer in the state the plan saw.
async fn verify_expectations(
    instance_id: &str,
    full_path: &Path,
    actions: &[FileAction],
    state: &State,
) -> crate::Result<()> {
    let installed = content_rows::get_instance_files(instance_id, &state.pool)
        .await?
        .into_iter()
        .filter(|file| !file.missing)
        .map(|file| {
            (
                canonical(&file.relative_path).to_string(),
                file.sha1.to_ascii_lowercase(),
            )
        })
        .collect::<HashMap<_, _>>();
    for action in actions {
        let matches = match action {
            FileAction::Install {
                path,
                replaces: None,
                ..
            } => {
                let managed =
                    crate::state::content_store::is_managed_content_path(path);
                current_sha1(&installed, full_path, path, managed)
                    .await?
                    .is_none()
            }
            FileAction::Install {
                replaces: Some(existing),
                ..
            }
            | FileAction::Remove { existing } => current_sha1(
                &installed,
                full_path,
                &existing.path,
                existing.managed,
            )
            .await?
            .is_some_and(|sha1| sha1.eq_ignore_ascii_case(&existing.sha1)),
            FileAction::MergeServers { .. } => true,
        };
        if !matches {
            tracing::info!(
                instance_id,
                paths = ?action.paths(),
                "modpack layer file changed since planning."
            );
            return Err(crate::ErrorKind::ModpackPlanExpired.into());
        }
    }
    Ok(())
}

async fn current_sha1(
    installed: &HashMap<String, String>,
    full_path: &Path,
    path: &str,
    managed: bool,
) -> crate::Result<Option<String>> {
    if managed {
        Ok(installed.get(path).cloned())
    } else {
        hash_instance_file(full_path, path).await
    }
}

/// Records an applied import: the layer, its declarations and resolutions.
pub(crate) async fn finish_import(
    instance_id: &str,
    import: &LayerImport,
    state: &State,
) -> crate::Result<()> {
    if import.links_instance {
        let link = match &import.layer.modrinth_project_id {
            Some(project_id)
                if import.layer.source_type
                    == storage::LayerSourceType::Modrinth =>
            {
                InstanceLink::ModrinthModpack {
                    project_id: project_id.clone(),
                    version_id: import
                        .layer
                        .modrinth_version_id
                        .clone()
                        .unwrap_or_default(),
                }
            }
            Some(_) | None => InstanceLink::ImportedModpack {
                project_id: import.layer.modrinth_project_id.clone(),
                version_id: import.layer.modrinth_version_id.clone(),
                name: Some(import.layer.name.clone()),
                version_number: import.layer.version_number.clone(),
                filename: import.layer.filename.clone(),
            },
        };
        let source_kind =
            super::plan::layer_source_kind(import.layer.source_type);
        crate::state::edit_instance(
            instance_id,
            EditInstance {
                link: Some(link),
                content_set_patch: Some(AppliedContentSetPatch {
                    source_kind: Some(source_kind),
                    ..Default::default()
                }),
                ..Default::default()
            },
            state,
        )
        .await?;
        storage::record_layer_zero_declarations(
            instance_id,
            &import.declarations,
            &state.pool,
        )
        .await?;
        write_resolutions(instance_id, &import.diff, None, state).await
    } else {
        write_resolutions(
            instance_id,
            &import.diff,
            Some((&import.layer, import.declarations.as_slice())),
            state,
        )
        .await
    }
}

/// Records an applied update: the layer's new version or revision, its
/// declarations and the resolutions. A collision that kept its current
/// version leaves the layer needing attention (decision #16).
pub(crate) async fn finish_update(
    instance_id: &str,
    update: &LayerImport,
    state: &State,
) -> crate::Result<()> {
    let status = if update.needs_attention {
        storage::LayerSyncStatus::NeedsAttention
    } else {
        storage::LayerSyncStatus::UpToDate
    };
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    storage::record_layer_update(
        instance_id,
        &update.layer,
        &update.declarations,
        status,
        &mut tx,
    )
    .await?;
    write_resolutions_in(instance_id, &update.diff, &mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Records a removed layer. Layer 0 is removed by unlinking the instance's
/// modpack, which the link mirror turns into deleting the layer.
/// Files of the layer no other layer declares, `released_paths`, become
/// local content.
pub(crate) async fn finish_remove(
    instance_id: &str,
    content_set_id: &str,
    layer: &ModpackLayer,
    released_paths: &[String],
    diff: &Diff,
    state: &State,
) -> crate::Result<()> {
    if layer.position == 0 {
        crate::state::edit_instance(
            instance_id,
            EditInstance {
                link: Some(InstanceLink::Unmanaged),
                content_set_patch: Some(AppliedContentSetPatch {
                    source_kind: Some(ContentSourceKind::Local),
                    ..Default::default()
                }),
                ..Default::default()
            },
            state,
        )
        .await?;
    }
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    storage::release_layer_files(
        instance_id,
        content_set_id,
        released_paths,
        &mut tx,
    )
    .await?;
    storage::delete_layer(instance_id, &layer.id, &mut tx).await?;
    write_resolutions_in(instance_id, diff, &mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Records the resolutions of a layer 0 update and flags the layer when a
/// collision kept its current version (decision #16).
pub(crate) async fn finish_layer_zero_update(
    instance_id: &str,
    diff: &Diff,
    needs_attention: bool,
    state: &State,
) -> crate::Result<()> {
    write_resolutions(instance_id, diff, None, state).await?;
    if needs_attention
        && let Some(layer) = super::list_layers(instance_id, &state.pool)
            .await?
            .into_iter()
            .find(|layer| layer.position == 0)
    {
        storage::set_sync_status(
            &layer.id,
            storage::LayerSyncStatus::NeedsAttention,
            &state.pool,
        )
        .await?;
    }
    Ok(())
}

async fn write_resolutions(
    instance_id: &str,
    diff: &Diff,
    new_layer: Option<(&storage::NewLayer, &[storage::DeclaredFile])>,
    state: &State,
) -> crate::Result<()> {
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some((layer, declarations)) = new_layer {
        storage::insert_layer(instance_id, layer, declarations, &mut tx)
            .await?;
    }
    write_resolutions_in(instance_id, diff, &mut tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn write_resolutions_in(
    instance_id: &str,
    diff: &Diff,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> crate::Result<()> {
    for project_id in &diff.cleared_resolutions {
        storage::delete_resolution(instance_id, project_id, tx).await?;
    }
    for resolution in &diff.resolutions {
        storage::upsert_resolution(instance_id, resolution, tx).await?;
    }
    Ok(())
}
