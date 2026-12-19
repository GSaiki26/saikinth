use crate::State;
use crate::api::instance::CONFIG_FILE_EXTENSIONS;
use crate::api::instance::GameOptionsPackSource;
use crate::api::instance::modpack_layers::{DeclaredFile, DeclaredFileKind};
use crate::api::instance::synced_servers::MODPACK_SERVER_PATHS;
use crate::event::emit::loading_try_for_each_concurrent;
use crate::install::DisabledClientOnlyContent;
use crate::install::{
    InstallErrorContext, InstallJobEventKind, InstallPhaseDetails,
    InstallPhaseId, InstallProgress, InstallProgressReporter,
    InstallProgressSecondary,
};
use crate::pack::install_from::{
    EnvType, PackFile, PackFileHash, set_instance_information,
};
use crate::state::instances::ContentSourceKind;
use crate::state::instances::commands::{
    ContentOrigin, InstallContent, install_stored_file,
};
use crate::state::{
    CachedEntry, CachedFile, EditInstance, InstanceInstallStage, InstanceKind,
    SideType,
};
use crate::util::fetch::{
    DownloadMeta, DownloadReason, FetchProgressFn, fetch_content_file,
};
use crate::util::io;
use anyhow::{Context, anyhow, bail};
use futures::StreamExt;
use path_util::SafeRelativeUtf8UnixPathBuf;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use super::install_from::{CreatePack, CreatePackFile, PackFormat};
use crate::data::ProjectType;
use std::io::{BufReader, Cursor, ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};

use tokio::sync::Mutex;

type ExtractProgressFn<'a> = dyn FnMut(u64) -> Pin<Box<dyn Future<Output = crate::Result<()>> + Send + 'a>>
    + Send
    + 'a;
type HashProgressFn<'a> = dyn FnMut(u64) -> crate::Result<()> + Send + 'a;
const MODPACK_CONTENT_DOWNLOAD_CONCURRENCY: usize = 4;
const MRPACK_WARNING_IGNORED_EXTENSIONS: &[&str] = &["rpo"];

/// The side of a modpack an instance installs: its environment and its
/// overrides folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PackSide {
    Client,
    Server,
}

impl PackSide {
    /// Clients install the client side of a pack, local servers its server
    /// side.
    pub(crate) fn of(kind: InstanceKind) -> Self {
        match kind {
            InstanceKind::Client => Self::Client,
            InstanceKind::LocalServer => Self::Server,
        }
    }

    fn env(self) -> EnvType {
        match self {
            Self::Client => EnvType::Client,
            Self::Server => EnvType::Server,
        }
    }

    pub(crate) fn overrides_dir(self) -> &'static str {
        match self {
            Self::Client => "client-overrides",
            Self::Server => "server-overrides",
        }
    }

    /// Path of an archive entry below `overrides/` or this side's overrides
    /// folder.
    pub(crate) fn override_relative(self, name: &str) -> Option<&str> {
        name.strip_prefix("overrides/").or_else(|| {
            name.strip_prefix(self.overrides_dir())?.strip_prefix('/')
        })
    }

    pub(crate) fn is_unsupported(self, file: &PackFile) -> bool {
        file.env.as_ref().is_some_and(|env| {
            env.get(&self.env()) == Some(&SideType::Unsupported)
        })
    }

    /// Client instances leave out files the client does not support.
    pub(crate) fn skips(self, file: &PackFile) -> bool {
        self == Self::Client && self.is_unsupported(file)
    }

    /// Local servers install every file, disabling those the server does
    /// not support.
    pub(crate) fn installs_disabled(self, file: &PackFile) -> bool {
        self == Self::Server && self.is_unsupported(file)
    }
}

/// Result of installing a modpack archive into an instance.
pub(crate) struct InstalledMrpack {
    pub(crate) disabled_client_only: Vec<DisabledClientOnlyContent>,
}

fn is_ignored_mrpack_warning_file(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            CONFIG_FILE_EXTENSIONS
                .iter()
                .chain(MRPACK_WARNING_IGNORED_EXTENSIONS)
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

#[derive(Clone)]
struct ModpackContentInstallContext {
    instance_id: String,
    instance_path: String,
    instance_full_path: PathBuf,
    download_meta: DownloadMeta,
    pack_version_id: Option<String>,
    pack_project_id: Option<String>,
    reporter: InstallProgressReporter,
    modpack_details: InstallPhaseDetails,
    content_progress: Arc<AtomicU64>,
    content_bytes_progress: Arc<AtomicU64>,
    active_download_bytes: Arc<Mutex<HashMap<String, u64>>>,
    file_infos_by_hash: Arc<HashMap<String, CachedFile>>,
    num_files: usize,
    content_total_bytes: u64,
    side: PackSide,
    disabled_client_only: Arc<Mutex<Vec<DisabledClientOnlyContent>>>,
}

impl ModpackContentInstallContext {
    async fn mark_downloaded(
        &self,
        file_size: u64,
        event: InstallJobEventKind,
    ) -> crate::Result<()> {
        let current = self.content_progress.fetch_add(1, Ordering::Relaxed) + 1;
        let current_bytes = self
            .content_bytes_progress
            .fetch_add(file_size, Ordering::Relaxed)
            + file_size;

        self.reporter
            .update_with_events(
                InstallPhaseId::DownloadingContent,
                Some(InstallProgress {
                    current,
                    total: self.num_files as u64,
                    secondary: (self.content_total_bytes > 0).then_some(
                        InstallProgressSecondary {
                            current: current_bytes
                                .min(self.content_total_bytes),
                            total: self.content_total_bytes,
                        },
                    ),
                }),
                self.modpack_details.clone(),
                vec![event],
            )
            .await
    }

    async fn remove_active_download(&self, path: &str) {
        let mut active_download_bytes = self.active_download_bytes.lock().await;
        active_download_bytes.remove(path);
    }

    async fn update_active_download(
        &self,
        path: String,
        downloaded: u64,
    ) -> u64 {
        let mut active_download_bytes = self.active_download_bytes.lock().await;
        active_download_bytes.insert(path, downloaded);
        active_download_bytes.values().sum::<u64>()
    }
}

trait ZipReadSeek: Read + Seek + Send {}

impl<T: Read + Seek + Send> ZipReadSeek for T {}

type MrpackZipArchive = zip::ZipArchive<Box<dyn ZipReadSeek>>;

#[derive(Clone)]
pub(crate) struct MrpackZipEntry {
    pub(crate) name: String,
    pub(crate) size: u64,
}

pub(crate) struct MrpackZipReader {
    archive: Arc<std::sync::Mutex<MrpackZipArchive>>,
    entries: Vec<MrpackZipEntry>,
}

impl MrpackZipReader {
    pub(crate) async fn new(file: &CreatePackFile) -> crate::Result<Self> {
        let source = match file {
            CreatePackFile::Bytes(bytes) => either::Either::Left(bytes.clone()),
            CreatePackFile::Downloaded(file) => {
                either::Either::Right(file.path().to_path_buf())
            }
            CreatePackFile::Path(path) => either::Either::Right(path.clone()),
        };
        tokio::task::spawn_blocking(move || -> crate::Result<Self> {
            let source: Box<dyn ZipReadSeek> = match source {
                either::Either::Left(bytes) => Box::new(Cursor::new(bytes)),
                either::Either::Right(path) => {
                    Box::new(BufReader::new(std::fs::File::open(path)?))
                }
            };
            let mut archive = zip::ZipArchive::new(source).context(
                crate::ErrorKind::InputError(
                    "failed to read input modpack zip".to_string(),
                ),
            )?;
            let entries = (0..archive.len())
                .map(|index| -> crate::Result<MrpackZipEntry> {
                    let entry = archive.by_index_raw(index)?;
                    Ok(MrpackZipEntry {
                        name: entry.name()?.into_owned(),
                        size: entry.size(),
                    })
                })
                .collect::<crate::Result<Vec<_>>>()?;
            Ok(Self {
                archive: Arc::new(std::sync::Mutex::new(archive)),
                entries,
            })
        })
        .await?
    }

    pub(crate) fn entries(&self) -> &[MrpackZipEntry] {
        &self.entries
    }

    pub(crate) async fn read_entry_to_string(
        &mut self,
        index: usize,
    ) -> crate::Result<String> {
        let archive = Arc::clone(&self.archive);
        tokio::task::spawn_blocking(move || -> crate::Result<String> {
            let mut archive = archive
                .lock()
                .map_err(|_| anyhow!("modpack ZIP reader lock poisoned"))?;
            let mut entry = archive.by_index(index)?;
            let mut value = String::new();
            entry.read_to_string(&mut value)?;
            Ok(value)
        })
        .await?
    }

    /// Reads an entry as UTF-8 text, or `None` when it is larger than
    /// `limit` bytes or not UTF-8. Reading stops past the limit whatever size
    /// the archive declares, so an untrusted entry cannot exhaust memory.
    pub(crate) async fn read_bounded_entry_to_string(
        &mut self,
        index: usize,
        limit: u64,
    ) -> crate::Result<Option<String>> {
        let archive = Arc::clone(&self.archive);
        tokio::task::spawn_blocking(move || -> crate::Result<Option<String>> {
            let mut archive = archive
                .lock()
                .map_err(|_| anyhow!("modpack ZIP reader lock poisoned"))?;
            let entry = archive.by_index(index)?;
            if entry.size() > limit {
                return Ok(None);
            }
            let mut value = Vec::new();
            entry.take(limit + 1).read_to_end(&mut value)?;
            if value.len() as u64 > limit {
                return Ok(None);
            }
            Ok(String::from_utf8(value).ok())
        })
        .await?
    }

    pub(crate) async fn read_entry_to_bytes(
        &mut self,
        index: usize,
    ) -> crate::Result<Vec<u8>> {
        let archive = Arc::clone(&self.archive);
        tokio::task::spawn_blocking(move || -> crate::Result<Vec<u8>> {
            let mut archive = archive
                .lock()
                .map_err(|_| anyhow!("modpack ZIP reader lock poisoned"))?;
            let mut entry = archive.by_index(index)?;
            let mut value = Vec::new();
            entry.read_to_end(&mut value)?;
            Ok(value)
        })
        .await?
    }

    pub(crate) async fn hash_entry(
        &mut self,
        index: usize,
        mut progress: Option<&mut HashProgressFn<'_>>,
    ) -> crate::Result<(u64, String)> {
        let archive = Arc::clone(&self.archive);
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let task = tokio::task::spawn_blocking(move || -> crate::Result<_> {
            let mut archive = archive
                .lock()
                .map_err(|_| anyhow!("modpack ZIP reader lock poisoned"))?;
            hash_zip_entry(archive.by_index(index)?, |bytes| {
                sender
                    .blocking_send(bytes)
                    .map_err(|_| anyhow!("modpack hashing cancelled"))
            })
        });
        while let Some(bytes) = receiver.recv().await {
            if let Some(progress) = progress.as_mut() {
                progress(bytes)?;
            }
        }
        task.await?
    }

    pub(crate) async fn extract_entry(
        &mut self,
        index: usize,
        path: &Path,
        semaphore: &crate::util::fetch::IoSemaphore,
        mut progress: Option<&mut ExtractProgressFn<'_>>,
    ) -> crate::Result<(u64, String)> {
        let _permit = semaphore.0.acquire().await?;
        let archive = Arc::clone(&self.archive);
        let destination = path.to_path_buf();
        let path = destination.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let task = tokio::task::spawn_blocking(move || -> crate::Result<_> {
            let mut archive = archive
                .lock()
                .map_err(|_| anyhow!("modpack ZIP reader lock poisoned"))?;
            extract_zip_entry(archive.by_index(index)?, &path, |bytes| {
                sender
                    .blocking_send(bytes)
                    .map_err(|_| anyhow!("modpack extraction cancelled"))
            })
        });
        while let Some(bytes) = receiver.recv().await {
            if let Some(progress) = progress.as_mut() {
                progress(bytes).await?;
            }
        }
        let (temporary, size, hash) = task.await??;
        // Keep publication in this task so cancellation cannot detach a pending rename.
        temporary.persist(&destination).map_err(|error| {
            io::IOError::with_path(error.error, &destination)
        })?;
        Ok((size, hash))
    }
}

fn hash_zip_entry(
    mut reader: impl Read,
    mut progress: impl FnMut(u64) -> crate::Result<()>,
) -> crate::Result<(u64, String)> {
    let mut hasher = sha1_smol::Sha1::new();
    let mut size = 0;
    let mut buffer = vec![0; 262144];
    loop {
        let bytes_read = reader.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
        size += bytes_read as u64;
        progress(bytes_read as u64)?;
    }
    Ok((size, hasher.digest().to_string()))
}

/// A modpack archive with its parsed index, read for one side.
pub(crate) struct ParsedPack {
    pub(crate) reader: MrpackZipReader,
    pub(crate) pack: PackFormat,
    pub(crate) side: PackSide,
}

/// Opens a modpack archive and parses its index.
pub(crate) async fn read_pack(
    file: &CreatePackFile,
    side: PackSide,
) -> crate::Result<ParsedPack> {
    let mut reader = MrpackZipReader::new(file).await?;
    let pack = parse_manifest(&mut reader).await?;
    Ok(ParsedPack { reader, pack, side })
}

/// Reads `modrinth.index.json` and checks the pack targets Minecraft.
async fn parse_manifest(
    zip_reader: &mut MrpackZipReader,
) -> crate::Result<PackFormat> {
    let Some(manifest_idx) = zip_reader
        .entries()
        .iter()
        .position(|f| matches!(f.name.as_str(), "modrinth.index.json"))
    else {
        bail!(crate::ErrorKind::InputError(
            "no pack manifest found in mrpack".to_string(),
        ));
    };

    let manifest = zip_reader.read_entry_to_string(manifest_idx).await?;
    let pack: PackFormat = serde_json::from_str(&manifest)?;
    if &*pack.game != "minecraft" {
        bail!(crate::ErrorKind::InputError(
            "pack does not support Minecraft".to_string(),
        ));
    }
    Ok(pack)
}

/// An override entry of a pack archive installed on one side.
pub(crate) struct PackOverrideEntry {
    pub(crate) index: usize,
    pub(crate) relative_path: String,
}

impl ParsedPack {
    /// Files the pack installs on its side: its index entries plus every
    /// override, hashed.
    pub(crate) async fn declarations(
        &mut self,
    ) -> crate::Result<Vec<DeclaredFile>> {
        pack_declarations(&mut self.reader, &self.pack, self.side).await
    }
}

/// Override entries `side` installs from an archive, shared ones first so a
/// side override at the same path replaces them.
pub(crate) fn side_override_entries(
    reader: &MrpackZipReader,
    side: PackSide,
) -> Vec<PackOverrideEntry> {
    let mut shared = Vec::new();
    let mut own = Vec::new();
    for (index, entry) in reader.entries().iter().enumerate() {
        let name = entry.name.as_str();
        if name.ends_with('/') || !is_supported_override_path(name) {
            continue;
        }
        let Some(relative_path) = side.override_relative(name) else {
            continue;
        };
        let override_entry = PackOverrideEntry {
            index,
            relative_path: relative_path.to_string(),
        };
        if name.starts_with("overrides/") {
            shared.push(override_entry);
        } else {
            own.push(override_entry);
        }
    }
    shared.extend(own);
    shared
}

/// Files a pack installs on `side`: its index entries plus every override,
/// hashed.
async fn pack_declarations(
    reader: &mut MrpackZipReader,
    pack: &PackFormat,
    side: PackSide,
) -> crate::Result<Vec<DeclaredFile>> {
    let mut files = std::collections::BTreeMap::new();
    for file in &pack.files {
        if side.skips(file) {
            continue;
        }
        let Some(sha1) = file.hashes.get(&PackFileHash::Sha1) else {
            continue;
        };
        let (project_id, version_id) = file
            .downloads
            .iter()
            .find_map(|url| modrinth_ids_from_url(url))
            .map_or((None, None), |(project, version)| {
                (Some(project), version)
            });
        let relative_path = file.path.to_string();
        files.insert(
            relative_path.clone(),
            DeclaredFile {
                relative_path,
                kind: DeclaredFileKind::Content,
                sha1: sha1.to_ascii_lowercase(),
                sha512: file
                    .hashes
                    .get(&PackFileHash::Sha512)
                    .map(|hash| hash.to_ascii_lowercase()),
                project_id,
                version_id,
                side_unsupported: side.is_unsupported(file),
            },
        );
    }
    for entry in side_override_entries(reader, side) {
        let (_, sha1) = reader.hash_entry(entry.index, None).await?;
        files.insert(
            entry.relative_path.clone(),
            DeclaredFile {
                relative_path: entry.relative_path,
                kind: DeclaredFileKind::Override,
                sha1,
                sha512: None,
                project_id: None,
                version_id: None,
                side_unsupported: false,
            },
        );
    }
    Ok(files.into_values().collect())
}

/// Project and version ids from a Modrinth CDN URL
/// (`.../data/<project>/versions/<version>/<file>`).
pub(crate) fn modrinth_ids_from_url(
    url: &str,
) -> Option<(String, Option<String>)> {
    let mut parts = url.split('/').skip_while(|part| *part != "data");
    parts.next()?;
    let project_id = parts.next().filter(|part| !part.is_empty())?;
    let version_id = match parts.next() {
        Some("versions") => parts
            .next()
            .filter(|part| !part.is_empty())
            .map(ToString::to_string),
        _ => None,
    };
    Some((project_id.to_string(), version_id))
}

pub(crate) async fn get_external_files_from_mrpack(
    file: &CreatePackFile,
    mut progress: impl FnMut(u64, u64) -> crate::Result<()> + Send,
) -> crate::Result<Vec<String>> {
    let mut zip_reader = MrpackZipReader::new(file).await?;
    let Some(manifest_idx) = zip_reader
        .entries()
        .iter()
        .position(|entry| matches!(entry.name.as_str(), "modrinth.index.json"))
    else {
        bail!(crate::ErrorKind::InputError(
            "no pack manifest found in mrpack".to_string(),
        ));
    };

    let manifest = zip_reader.read_entry_to_string(manifest_idx).await?;
    let pack: PackFormat = serde_json::from_str(&manifest)?;
    let mut destinations = HashMap::<String, String>::new();
    for file in &pack.files {
        if file.env.as_ref().is_some_and(|env| {
            env.get(&EnvType::Client) == Some(&SideType::Unsupported)
        }) {
            continue;
        }
        let path = file.path.as_str();
        if crate::state::content_store::is_managed_content_path(path) {
            let canonical = path.trim_end_matches(".disabled").to_string();
            if let Some(previous) =
                destinations.insert(canonical, path.to_string())
            {
                bail!(crate::ErrorKind::InputError(format!(
                    "modpack content paths {previous} and {path} refer to the same file"
                )));
            }
        }
    }
    for entry in zip_reader.entries() {
        let name = entry.name.as_str();
        let Some(path) = name
            .strip_prefix("overrides/")
            .or_else(|| name.strip_prefix("client-overrides/"))
        else {
            continue;
        };
        if crate::state::content_store::is_managed_content_path(path) {
            let canonical = path.trim_end_matches(".disabled").to_string();
            if let Some(previous) =
                destinations.insert(canonical, path.to_string())
            {
                // Overrides may replace the same physical path, but must not change its enabled form.
                if previous != path {
                    bail!(crate::ErrorKind::InputError(format!(
                        "modpack content paths {previous} and {path} refer to the same file"
                    )));
                }
            }
        }
    }

    let mut candidates = pack
        .files
        .into_iter()
        .filter_map(|file| {
            let path = file.path.as_str();
            if is_ignored_mrpack_warning_file(path) {
                return None;
            }
            let hash = file.hashes.get(&PackFileHash::Sha1)?.clone();
            let file_name = path.rsplit('/').next()?.to_string();
            Some((file_name, hash))
        })
        .collect::<Vec<_>>();

    let override_entries = zip_reader
        .entries()
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let path = entry.name.as_str();
            let relative_path = external_override_relative_path(path)?;
            let file_name = relative_path.rsplit('/').next()?.to_string();
            Some((index, file_name, entry.size))
        })
        .collect::<Vec<_>>();

    let total_bytes = override_entries
        .iter()
        .map(|(_, _, size)| size)
        .sum::<u64>();
    let min_delta = (total_bytes / 200).max(256 * 1024);
    let mut current_bytes = 0_u64;
    let mut last_reported_bytes = 0_u64;
    let mut report_progress = |bytes_read: u64| {
        current_bytes = current_bytes.saturating_add(bytes_read);
        if current_bytes >= total_bytes
            || current_bytes.saturating_sub(last_reported_bytes) < min_delta
        {
            return Ok(());
        }

        last_reported_bytes = current_bytes;
        progress(current_bytes.min(total_bytes), total_bytes)
    };

    for (index, file_name, _) in override_entries {
        let (_, hash) = zip_reader
            .hash_entry(index, Some(&mut report_progress))
            .await?;
        candidates.push((file_name, hash));
    }

    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let state = State::get().await?;
    let hashes = candidates
        .iter()
        .map(|(_, hash)| hash.as_str())
        .collect::<Vec<_>>();
    let recognized_hashes = match CachedEntry::get_file_many(
        &hashes,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await
    {
        Ok(files) => files
            .into_iter()
            .map(|file| file.hash)
            .collect::<HashSet<_>>(),
        Err(err) => {
            tracing::warn!("Failed to look up files in imported mrpack: {err}");
            HashSet::new()
        }
    };

    let mut external_files = candidates
        .into_iter()
        .filter_map(|(file_name, hash)| {
            (!recognized_hashes.contains(&hash)).then_some(file_name)
        })
        .collect::<Vec<_>>();
    external_files.sort();
    external_files.dedup();
    Ok(external_files)
}

pub(crate) async fn get_external_file_hashing_size_from_mrpack(
    file: &CreatePackFile,
) -> crate::Result<u64> {
    let zip_reader = MrpackZipReader::new(file).await?;
    Ok(zip_reader
        .entries()
        .iter()
        .filter_map(|entry| {
            let path = entry.name.as_str();
            external_override_relative_path(path).map(|_| entry.size)
        })
        .sum())
}

fn external_override_relative_path(path: &str) -> Option<&str> {
    let relative_path = path
        .strip_prefix("overrides/")
        .or_else(|| path.strip_prefix("client-overrides/"))?;
    (!path.ends_with('/')
        && !is_ignored_mrpack_warning_file(relative_path)
        && ProjectType::get_from_parent_folder(relative_path).is_some())
    .then_some(relative_path)
}

pub(crate) fn is_supported_override_path(path: &str) -> bool {
    SafeRelativeUtf8UnixPathBuf::try_from(path.to_string()).is_ok()
        && path
            .strip_prefix("overrides/")
            .or_else(|| path.strip_prefix("client-overrides/"))
            .or_else(|| path.strip_prefix("server-overrides/"))
            .is_some_and(|relative_path| {
                crate::state::content_store::validate_relative(relative_path)
                    .is_ok()
            })
}

fn extract_zip_entry(
    mut reader: impl Read,
    path: &Path,
    mut progress: impl FnMut(u64) -> crate::Result<()>,
) -> crate::Result<(tempfile::TempPath, u64, String)> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| io::IOError::with_path(error, parent))?;
    }
    let parent = path.parent().ok_or_else(|| {
        io::IOError::from(std::io::Error::other(
            "could not get parent directory for temporary file",
        ))
    })?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| io::IOError::with_path(error, parent))?;
    let mut hasher = sha1_smol::Sha1::new();
    let mut size = 0;
    let mut buffer = vec![0; 262144];
    loop {
        let bytes_read = reader.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        temporary
            .write_all(&buffer[..bytes_read])
            .map_err(|error| io::IOError::with_path(error, temporary.path()))?;
        hasher.update(&buffer[..bytes_read]);
        size += bytes_read as u64;
        progress(bytes_read as u64)?;
    }
    temporary
        .flush()
        .map_err(|error| io::IOError::with_path(error, temporary.path()))?;
    Ok((
        temporary.into_temp_path(),
        size,
        hasher.digest().to_string(),
    ))
}

pub(crate) fn install_zipped_mrpack_files_with_reporter(
    create_pack: CreatePack,
    ignore_lock: bool,
    reason: DownloadReason,
    reporter: InstallProgressReporter,
    ignore_modpack_servers: bool,
    preserve_icon: bool,
) -> impl Future<Output = crate::Result<InstalledMrpack>> + Send + 'static {
    Box::pin(install_zipped_mrpack_files_with_reporter_inner(
        create_pack,
        ignore_lock,
        reason,
        reporter,
        ignore_modpack_servers,
        preserve_icon,
    ))
}

async fn install_zipped_mrpack_files_with_reporter_inner(
    create_pack: CreatePack,
    ignore_lock: bool,
    reason: DownloadReason,
    reporter: InstallProgressReporter,
    ignore_modpack_servers: bool,
    preserve_icon: bool,
) -> crate::Result<InstalledMrpack> {
    let state = &State::get().await?;

    let file = create_pack.file;
    let description = create_pack.description.clone();
    let icon = create_pack.description.icon;
    let project_id = create_pack.description.project_id;
    let version_id = create_pack.description.version_id;
    let instance_id = create_pack.description.instance_id;
    let mut icon_exists = preserve_icon || icon.is_some();
    let source_path = pack_source_path(&file);

    reporter
        .set_context(
            InstallErrorContext::new("read modpack archive")
                .maybe_project_id(project_id.clone())
                .maybe_version_id(version_id.clone())
                .source_path(source_path.clone())
                .build(),
        )
        .await?;
    let mut zip_reader = MrpackZipReader::new(&file).await?;
    let instance_full_path =
        crate::api::instance::get_full_path(&instance_id).await?;
    let side = PackSide::of(
        crate::api::instance::get(&instance_id)
            .await?
            .ok_or(crate::ErrorKind::InputError(format!(
                "unknown instance {instance_id}"
            )))?
            .instance
            .kind,
    );
    let modpack_details = InstallPhaseDetails::Modpack {
        project_id: project_id.clone(),
        version_id: version_id.clone(),
        title: description.override_title.clone(),
    };
    reporter
        .update(
            InstallPhaseId::ReadingPackManifest,
            None,
            modpack_details.clone(),
        )
        .await?;
    reporter
        .set_context(
            InstallErrorContext::new("read modpack manifest")
                .maybe_project_id(project_id.clone())
                .maybe_version_id(version_id.clone())
                .source_path(source_path.clone())
                .entry_path("modrinth.index.json")
                .build(),
        )
        .await?;

    let mut pack = parse_manifest(&mut zip_reader).await?;

    reporter
        .update(InstallPhaseId::ResolvingPack, None, modpack_details.clone())
        .await?;
    let declarations = pack_declarations(&mut zip_reader, &pack, side).await?;
    let layered_update =
        crate::api::instance::modpack_layers::plan_layer_zero_update(
            &instance_id,
            &declarations,
            &pack.dependencies,
            modpack_source_kind(version_id.as_deref()),
            !ignore_modpack_servers,
            state,
        )
        .await?;
    let layer_paths = if layered_update.is_none() {
        crate::api::instance::modpack_layers::upper_layer_paths(
            &instance_id,
            &state.pool,
        )
        .await?
    } else {
        HashSet::new()
    };
    let is_layer_path = |path: &str| {
        layer_paths.contains(path.strip_suffix(".disabled").unwrap_or(path))
    };

    if !icon_exists {
        let icon_entry = zip_reader.entries().iter().enumerate().find_map(
            |(index, entry)| {
                let name = entry.name.as_str();
                (name == "icon.png"
                    || side.override_relative(name) == Some("icon.png"))
                .then_some(index)
            },
        );

        if let Some(icon_entry) = icon_entry {
            let icon_path = instance_full_path.join("icon.png");
            zip_reader
                .extract_entry(
                    icon_entry,
                    &icon_path,
                    &state.io_semaphore,
                    None,
                )
                .await?;
            crate::api::instance::edit_icon(&instance_id, Some(&icon_path))
                .await?;
            icon_exists = true;
        }
    }

    // Cache the modpack file hashes for later filtering of user-added content
    // Includes both manifest file hashes and computed hashes for override files
    if let Some(ref version_id) = version_id {
        let mut file_hashes: Vec<String> = pack
            .files
            .iter()
            .filter_map(|f| f.hashes.get(&PackFileHash::Sha1).cloned())
            .collect();

        // Also hash files from overrides folders (these aren't in modrinth.index.json)
        let override_entries: Vec<usize> = zip_reader
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let filename = entry.name.as_str();
                let is_override = (filename.starts_with("overrides/")
                    || filename.starts_with("client-overrides/")
                    || filename.starts_with("server-overrides/"))
                    && !filename.ends_with('/');
                is_override.then_some(index)
            })
            .collect();

        for index in override_entries {
            let (_, hash) = zip_reader.hash_entry(index, None).await?;
            file_hashes.push(hash);
        }

        let project_ids: Vec<String> = pack
            .files
            .iter()
            .filter_map(|f| {
                f.downloads.iter().find_map(|url| {
                    let parts: Vec<&str> = url.split('/').collect();
                    let data_idx = parts.iter().position(|&p| p == "data")?;
                    parts.get(data_idx + 1).map(|s| s.to_string())
                })
            })
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        tracing::info!(
            "Caching {} modpack file hashes and {} project IDs for version {}",
            file_hashes.len(),
            project_ids.len(),
            version_id
        );
        CachedEntry::cache_modpack_files(
            version_id,
            file_hashes,
            project_ids,
            mrpack_instance_paths(&file, side).await?,
            &state.pool,
        )
        .await?;
    } else {
        tracing::warn!(
            "No version_id available, skipping modpack file hash caching"
        );
    }

    set_instance_information(
        instance_id.clone(),
        &description,
        &pack.name,
        Some(&pack.version_id),
        &pack.dependencies,
        ignore_lock,
        &state.directories,
    )
    .await?;
    if let Some(update) = &layered_update {
        update
            .keep_highest_loader_version(&instance_id, state)
            .await?;
    }

    let metadata = crate::api::instance::get(&instance_id).await?.ok_or(
        crate::ErrorKind::InputError(format!("unknown instance {instance_id}")),
    )?;
    let instance_path = metadata.instance.path.clone();
    let download_meta = DownloadMeta {
        reason,
        game_version: metadata.applied_content_set.game_version.clone(),
        loader: metadata.applied_content_set.loader.as_str().to_string(),
        dependent_on: version_id.clone(),
    };

    if !layer_paths.is_empty() {
        let before = pack.files.len();
        pack.files.retain(|file| !is_layer_path(file.path.as_str()));
        tracing::info!(
            count = before - pack.files.len(),
            "modpack files left to modpack layers."
        );
    }
    let num_files = pack.files.len();
    let content_total_bytes = pack
        .files
        .iter()
        .map(|file| file.file_size as u64)
        .sum::<u64>();
    reporter
        .update_with_events(
            InstallPhaseId::DownloadingContent,
            Some(InstallProgress {
                current: 0,
                total: num_files as u64,
                secondary: (content_total_bytes > 0).then_some(
                    InstallProgressSecondary {
                        current: 0,
                        total: content_total_bytes,
                    },
                ),
            }),
            modpack_details.clone(),
            vec![InstallJobEventKind::ContentDownloadStarted {
                files: num_files as u64,
                bytes: (content_total_bytes > 0).then_some(content_total_bytes),
            }],
        )
        .await?;
    let content_progress = Arc::new(AtomicU64::new(0));
    let content_bytes_progress = Arc::new(AtomicU64::new(0));
    let active_download_bytes =
        Arc::new(Mutex::new(HashMap::<String, u64>::new()));
    let file_info_hashes = pack
        .files
        .iter()
        .filter_map(|file| {
            file.hashes.get(&PackFileHash::Sha1).map(String::as_str)
        })
        .collect::<Vec<_>>();
    let file_infos_by_hash = Arc::new(
        CachedEntry::get_file_many(
            &file_info_hashes,
            None,
            &state.pool,
            &state.api_semaphore,
        )
        .await?
        .into_iter()
        .map(|file| (file.hash.clone(), file))
        .collect::<HashMap<_, _>>(),
    );
    let content_context = ModpackContentInstallContext {
        instance_id: instance_id.clone(),
        instance_path: instance_path.clone(),
        instance_full_path: instance_full_path.clone(),
        download_meta,
        pack_version_id: version_id.clone(),
        pack_project_id: project_id.clone(),
        reporter: reporter.clone(),
        modpack_details: modpack_details.clone(),
        content_progress,
        content_bytes_progress,
        active_download_bytes,
        file_infos_by_hash,
        num_files,
        content_total_bytes,
        side,
        disabled_client_only: Arc::new(Mutex::new(Vec::new())),
    };
    if let Some(update) = &layered_update {
        let disabled =
            crate::api::instance::modpack_layers::apply_layer_zero_update(
                &instance_id,
                update,
                &mut zip_reader,
                &pack,
                version_id.as_deref(),
                &reporter,
                &modpack_details,
                state,
            )
            .await?;
        content_context
            .disabled_client_only
            .lock()
            .await
            .extend(disabled);
    } else {
        loading_try_for_each_concurrent(
            futures::stream::iter(pack.files).map(Ok::<PackFile, crate::Error>),
            Some(MODPACK_CONTENT_DOWNLOAD_CONCURRENCY),
            None,
            70.0,
            num_files,
            None,
            |project| {
                let content_context = content_context.clone();
                async move {
                    let project_size = project.file_size as u64;
                    let project_path = project.path.as_str().to_string();
                    let target_path = content_context
                        .instance_full_path
                        .join(project.path.as_str());

                    //TODO: Future update: prompt user for optional files in a modpack
                    let disabled =
                        content_context.side.installs_disabled(&project);
                    if content_context.side.skips(&project) {
                        content_context
                            .mark_downloaded(
                                project_size,
                                InstallJobEventKind::ContentFileSkipped {
                                    path: project_path,
                                    reason: "unsupported on client".to_string(),
                                },
                            )
                            .await?;
                        return Ok(());
                    }

                    let context = InstallErrorContext::new(
                        "download modpack content file",
                    )
                    .maybe_project_id(content_context.pack_project_id.clone())
                    .maybe_version_id(content_context.pack_version_id.clone())
                    .file_path(project_path.clone())
                    .target_path(target_path.display().to_string())
                    .urls(project.downloads.clone())
                    .maybe_expected_hash(
                        project.hashes.get(&PackFileHash::Sha1).cloned(),
                    )
                    .expected_size(project_size)
                    .build();
                    content_context
                        .reporter
                        .set_transient_context(context.clone())
                        .await?;

                    let progress_key = project_path.clone();
                    let progress_context = content_context.clone();
                    let min_download_progress_delta =
                        (project_size / 200).max(256 * 1024);
                    let mut last_reported_downloaded = 0_u64;
                    let mut report_download_progress =
                        move |downloaded: u64,
                              _total_size: u64|
                              -> Pin<
                            Box<dyn Future<Output = crate::Result<()>> + Send>,
                        > {
                            if downloaded < project_size
                                && downloaded
                                    .saturating_sub(last_reported_downloaded)
                                    < min_download_progress_delta
                            {
                                return Box::pin(async { Ok(()) });
                            }

                            last_reported_downloaded = downloaded;
                            let progress_context = progress_context.clone();
                            let progress_key = progress_key.clone();
                            Box::pin(async move {
                                let active_bytes = progress_context
                                    .update_active_download(
                                        progress_key,
                                        downloaded,
                                    )
                                    .await;
                                let current_bytes = progress_context
                                    .content_bytes_progress
                                    .load(Ordering::Relaxed)
                                    .saturating_add(active_bytes)
                                    .min(progress_context.content_total_bytes);
                                progress_context
                                    .reporter
                                    .update(
                                        InstallPhaseId::DownloadingContent,
                                        Some(InstallProgress {
                                            current: progress_context
                                                .content_progress
                                                .load(Ordering::Relaxed),
                                            total: progress_context.num_files
                                                as u64,
                                            secondary: (progress_context
                                                .content_total_bytes
                                                > 0)
                                            .then_some(
                                                InstallProgressSecondary {
                                                    current: current_bytes,
                                                    total: progress_context
                                                        .content_total_bytes,
                                                },
                                            ),
                                        }),
                                        progress_context
                                            .modpack_details
                                            .clone(),
                                    )
                                    .await?;
                                Ok(())
                            })
                        };
                    let progress = &mut report_download_progress
                        as &mut FetchProgressFn<'_>;
                    let file = match fetch_content_file(
                        state,
                        &project
                            .downloads
                            .iter()
                            .map(|x| &**x)
                            .collect::<Vec<&str>>(),
                        project
                            .hashes
                            .get(&PackFileHash::Sha512)
                            .map(String::as_str),
                        Some(project_size),
                        Some(&content_context.download_meta),
                        Some(progress),
                    )
                    .await
                    {
                        Ok(file) => {
                            content_context
                                .remove_active_download(&project_path)
                                .await;
                            file
                        }
                        Err(error) => {
                            content_context
                                .remove_active_download(&project_path)
                                .await;
                            content_context
                                .reporter
                                .persist_failure_context(context)
                                .await;
                            return Err(error);
                        }
                    };
                    let downloaded_bytes =
                        if file.reused { 0 } else { file.size };

                    if crate::state::content_store::is_managed_content_path(
                        &project_path,
                    ) {
                        let project_type =
                            ProjectType::get_from_parent_folder(&project_path)
                                .ok_or(crate::ErrorKind::InputError(
                                    "unsupported content path".to_string(),
                                ))?;
                        let file_info = project
                            .hashes
                            .get(&PackFileHash::Sha1)
                            .and_then(|hash| {
                                content_context.file_infos_by_hash.get(hash)
                            });
                        let stored_file =
                            file.store_file(&state.content_store).await?;
                        content_context
                            .reporter
                            .preserve_failure_context(
                                context.clone(),
                                install_stored_file(
                                    &content_context.instance_id,
                                    InstallContent {
                                        requested_path: &project_path,
                                        stored_file: &stored_file,
                                        project_type,
                                        source_kind: modpack_source_kind(
                                            content_context
                                                .pack_version_id
                                                .as_deref(),
                                        ),
                                        origin: file_info.map(|file| {
                                            ContentOrigin {
                                                project_id: &file.project_id,
                                                version_id: &file.version_id,
                                            }
                                        }),
                                        enabled_override: disabled
                                            .then_some(false),
                                        previous_path: None,
                                    },
                                    state,
                                )
                                .await,
                            )
                            .await?;
                        if disabled {
                            content_context
                                .disabled_client_only
                                .lock()
                                .await
                                .push(DisabledClientOnlyContent {
                                    path: project_path
                                        .strip_suffix(".disabled")
                                        .unwrap_or(&project_path)
                                        .to_string(),
                                    project_id: file_info
                                        .map(|file| file.project_id.clone()),
                                    name: None,
                                });
                        }
                    } else {
                        let destination = state
                            .content_store
                            .instance_path(
                                &content_context.instance_path,
                                &project_path,
                            )
                            .await?;
                        content_context
                            .reporter
                            .preserve_failure_context(
                                context.clone(),
                                file.copy_to(&destination, &state.io_semaphore)
                                    .await,
                            )
                            .await?;
                    }

                    content_context
                        .mark_downloaded(
                            project_size,
                            InstallJobEventKind::ContentFileCompleted {
                                path: project_path,
                                bytes: downloaded_bytes,
                                reused: file.reused,
                            },
                        )
                        .await?;
                    Ok(())
                }
            },
        )
        .await?;
    }

    let has_override = |path: &str| {
        zip_reader
            .entries()
            .iter()
            .any(|file| file.name.as_str() == path)
    };
    let side_override =
        |path: &str| has_override(&format!("{}/{path}", side.overrides_dir()));
    let has_client_options_override =
        has_override("client-overrides/options.txt");
    let has_options_override = has_override("overrides/options.txt");
    let has_client_yosbr_options_override =
        has_override("client-overrides/config/yosbr/options.txt");
    let has_yosbr_options_override =
        has_override("overrides/config/yosbr/options.txt");
    let has_client_default_options_override =
        has_override("client-overrides/config/defaultoptions/options.txt")
            || has_override(
                "client-overrides/config/defaultoptions/keybindings.txt",
            );
    let has_default_options_override =
        has_override("overrides/config/defaultoptions/options.txt")
            || has_override("overrides/config/defaultoptions/keybindings.txt");
    let override_file_entries = zip_reader
        .entries()
        .iter()
        .enumerate()
        .filter(|_| layered_update.is_none())
        .filter_map(|(index, file)| {
            let filename = file.name.as_str();
            let is_override = side.override_relative(filename).is_some()
                && !filename.ends_with('/');
            let shadowed_sync_override =
                filename.strip_prefix("overrides/").is_some_and(|path| {
                    (MODPACK_SERVER_PATHS.contains(&path)
                        || matches!(
                            path,
                            "options.txt"
                                | "config/yosbr/options.txt"
                                | "config/defaultoptions/options.txt"
                                | "config/defaultoptions/keybindings.txt"
                        ))
                        && side_override(path)
                });
            let ignored_servers = ignore_modpack_servers
                && side
                    .override_relative(filename)
                    .is_some_and(|path| MODPACK_SERVER_PATHS.contains(&path));
            let layer_path = side
                .override_relative(filename)
                .is_some_and(is_layer_path);
            let unsupported_path =
                is_override && !is_supported_override_path(filename);
            if unsupported_path {
                tracing::warn!(
                    "Skipping modpack override with an unsupported path: {filename}"
                );
            }
            (is_override
                && !shadowed_sync_override
                && !ignored_servers
                && !layer_path
                && !unsupported_path)
                .then(|| (index, file.clone()))
        })
        .collect::<Vec<_>>();
    let override_total_bytes = override_file_entries
        .iter()
        .map(|(_, file)| file.size)
        .sum::<u64>();
    let servers_override_path = MODPACK_SERVER_PATHS.into_iter().find(|path| {
        has_override(&format!("client-overrides/{path}"))
            || has_override(&format!("overrides/{path}"))
    });
    let game_options_override_source = if has_client_options_override {
        Some(GameOptionsPackSource::ClientOverrides)
    } else if has_options_override {
        Some(GameOptionsPackSource::Overrides)
    } else if has_client_yosbr_options_override {
        Some(GameOptionsPackSource::ClientOverridesYosbr)
    } else if has_yosbr_options_override {
        Some(GameOptionsPackSource::OverridesYosbr)
    } else if has_client_default_options_override {
        Some(GameOptionsPackSource::ClientOverridesDefaultOptions)
    } else if has_default_options_override {
        Some(GameOptionsPackSource::OverridesDefaultOptions)
    } else {
        None
    };
    let progress = (override_total_bytes > 0).then_some(InstallProgress {
        current: 0,
        total: override_total_bytes,
        secondary: None,
    });
    reporter
        .update(
            InstallPhaseId::ExtractingOverrides,
            progress,
            modpack_details.clone(),
        )
        .await?;

    let extracted_override_bytes = Arc::new(AtomicU64::new(0));
    let mut last_reported_override_bytes = 0_u64;
    let reporter_for_overrides = reporter.clone();
    let details_for_overrides = modpack_details.clone();
    let mut report_override_progress = |bytes_read: u64| -> Pin<
        Box<dyn Future<Output = crate::Result<()>> + Send>,
    > {
        let current = extracted_override_bytes
            .fetch_add(bytes_read, Ordering::Relaxed)
            + bytes_read;
        let min_delta = (override_total_bytes / 200).max(256 * 1024);
        if current < override_total_bytes
            && current.saturating_sub(last_reported_override_bytes) < min_delta
        {
            return Box::pin(async { Ok(()) });
        }

        last_reported_override_bytes = current;
        let reporter = reporter_for_overrides.clone();
        let details = details_for_overrides.clone();
        Box::pin(async move {
            reporter
                .update(
                    InstallPhaseId::ExtractingOverrides,
                    Some(InstallProgress {
                        current: current.min(override_total_bytes),
                        total: override_total_bytes,
                        secondary: None,
                    }),
                    details,
                )
                .await?;
            Ok(())
        })
    };

    for (index, file) in override_file_entries {
        let relative_override_file_path =
            SafeRelativeUtf8UnixPathBuf::try_from(file.name.to_string())?;
        let relative_override_file_path = relative_override_file_path
			.strip_prefix("overrides")
			.or_else(|_| relative_override_file_path.strip_prefix(side.overrides_dir()))
            .context(format!("failed to strip override prefix from override file path {relative_override_file_path}"))?;

        let managed = crate::state::content_store::is_managed_content_path(
            relative_override_file_path.as_str(),
        );
        let temporary = if managed {
            let (file, path) = state.content_store.temporary().await?;
            drop(file);
            Some(path)
        } else {
            None
        };
        let path = match &temporary {
            Some(path) => path.to_path_buf(),
            None => {
                state
                    .content_store
                    .instance_path(
                        &instance_path,
                        relative_override_file_path.as_str(),
                    )
                    .await?
            }
        };
        let override_context =
            InstallErrorContext::new("extract modpack override")
                .maybe_project_id(project_id.clone())
                .maybe_version_id(version_id.clone())
                .source_path(source_path.clone())
                .entry_path(file.name.as_str())
                .target_path(path.display().to_string())
                .build();
        reporter
            .set_transient_context(override_context.clone())
            .await?;
        let extract_result = if override_total_bytes > 0 {
            let progress =
                &mut report_override_progress as &mut ExtractProgressFn<'_>;
            zip_reader
                .extract_entry(
                    index,
                    &path,
                    &state.io_semaphore,
                    Some(progress),
                )
                .await
        } else {
            zip_reader
                .extract_entry(index, &path, &state.io_semaphore, None)
                .await
        };
        let (size, hash) = reporter
            .preserve_failure_context(override_context, extract_result)
            .await?;
        let modified_at_ns =
            crate::state::file_modified_at_ns(&io::metadata(&path).await?)?;

        {
            let _permit = state.installs.db_semaphore.acquire().await?;
            let record_context =
                InstallErrorContext::new("record modpack override")
                    .maybe_project_id(project_id.clone())
                    .maybe_version_id(version_id.clone())
                    .source_path(source_path.clone())
                    .entry_path(file.name.as_str())
                    .target_path(path.display().to_string())
                    .build();
            reporter
                .preserve_failure_context(
                    record_context.clone(),
                    crate::state::cache_file_hash_metadata(
                        &instance_path,
                        relative_override_file_path.as_str(),
                        size,
                        modified_at_ns,
                        hash.clone(),
                        ProjectType::get_from_parent_folder(
                            relative_override_file_path.as_str(),
                        ),
                        None,
                        &state.pool,
                    )
                    .await,
                )
                .await?;

            if managed
                && let Some(project_type) = ProjectType::get_from_parent_folder(
                    relative_override_file_path.as_str(),
                )
            {
                let stored_file = state.content_store.store_file(&path).await?;
                reporter
                    .preserve_failure_context(
                        record_context,
                        install_stored_file(
                            &instance_id,
                            InstallContent {
                                requested_path: relative_override_file_path
                                    .as_str(),
                                stored_file: &stored_file,
                                project_type,
                                source_kind: modpack_source_kind(
                                    version_id.as_deref(),
                                ),
                                origin: None,
                                enabled_override: None,
                                previous_path: None,
                            },
                            state,
                        )
                        .await,
                    )
                    .await?;
            }
        }
    }

    if side == PackSide::Client {
        if layered_update.is_some() {
            tracing::debug!(
                "modpack servers merged with the other layers' servers."
            );
        } else if ignore_modpack_servers {
            crate::api::instance::synced_servers::discard_modpack_servers(
                &instance_id,
                state,
            )
            .await?;
        } else {
            crate::api::instance::synced_servers::capture_modpack_server_override(
                &instance_id,
                servers_override_path,
            )
            .await?;
        }
        if let Err(error) =
            crate::api::instance::capture_game_options_pack_base(
                &instance_id,
                game_options_override_source,
            )
            .await
        {
            tracing::warn!(
                "The modpack was installed, but its options.txt could not be captured for game-settings sync: {error}"
            );
        }
    }
    crate::api::instance::reconcile_instance_after_pack_update(&instance_id)
        .await?;

    crate::api::instance::modpack_layers::record_layer_zero_declarations(
        &instance_id,
        &declarations,
        &state.pool,
    )
    .await?;
    if let Some(update) = &layered_update {
        update.finish(&instance_id, state).await?;
    }

    // If the icon doesn't exist, we expect icon.png to be a potential icon.
    // If it doesn't exist, and an override to icon.png exists, cache and use that
    let potential_icon = instance_full_path.join("icon.png");
    if !icon_exists && potential_icon.exists() {
        crate::api::instance::edit_icon(&instance_id, Some(&potential_icon))
            .await?;
    }

    crate::launcher::install_minecraft_for_instance_id_with_reporter(
        &instance_id,
        false,
        Some(reporter.clone()),
        state,
    )
    .await?;
    reporter.clear_context().await?;

    let disabled_client_only =
        std::mem::take(&mut *content_context.disabled_client_only.lock().await);
    Ok(InstalledMrpack {
        disabled_client_only: name_disabled_content(disabled_client_only).await,
    })
}

/// Adds project names to disabled content, leaving them out when the
/// projects cannot be looked up.
pub(crate) async fn name_disabled_content(
    mut content: Vec<DisabledClientOnlyContent>,
) -> Vec<DisabledClientOnlyContent> {
    content.sort_by(|a, b| a.path.cmp(&b.path));
    let ids = content
        .iter()
        .filter_map(|item| item.project_id.as_deref())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return content;
    }
    let names = match crate::cache::get_project_many(&ids, None).await {
        Ok(projects) => projects
            .into_iter()
            .map(|project| (project.id, project.title))
            .collect::<HashMap<_, _>>(),
        Err(error) => {
            tracing::warn!(
                error_kind = crate::error_code(&error),
                error = %error,
                count = ids.len(),
                "naming disabled client-only content failed."
            );
            return content;
        }
    };
    for item in &mut content {
        item.name = item
            .project_id
            .as_ref()
            .and_then(|project_id| names.get(project_id))
            .cloned();
    }
    content
}

fn pack_source_path(file: &CreatePackFile) -> String {
    match file {
        CreatePackFile::Bytes(_) => "downloaded mrpack bytes".to_string(),
        CreatePackFile::Downloaded(_) => "downloaded mrpack file".to_string(),
        CreatePackFile::Path(path) => path.display().to_string(),
    }
}

pub(crate) fn modpack_source_kind(
    version_id: Option<&str>,
) -> ContentSourceKind {
    if version_id.is_some() {
        ContentSourceKind::ModrinthModpack
    } else {
        ContentSourceKind::ImportedModpack
    }
}

/// Instance-relative paths installing or removing this pack can write: its
/// manifest files, its overrides and the instance icon.
pub(crate) async fn mrpack_instance_paths(
    mrpack_file: &CreatePackFile,
    side: PackSide,
) -> crate::Result<Vec<String>> {
    let mut zip_reader = MrpackZipReader::new(mrpack_file).await?;
    let Some(manifest_idx) = zip_reader
        .entries()
        .iter()
        .position(|f| matches!(f.name.as_str(), "modrinth.index.json"))
    else {
        return Err(crate::Error::from(crate::ErrorKind::InputError(
            "No pack manifest found in mrpack".to_string(),
        )));
    };
    let manifest = zip_reader.read_entry_to_string(manifest_idx).await?;
    let pack: PackFormat = serde_json::from_str(&manifest)?;

    let mut paths = vec!["icon.png".to_string()];
    paths.extend(pack.files.iter().map(|file| file.path.to_string()));
    for entry in zip_reader.entries() {
        let filename = entry.name.as_str();
        if filename.ends_with('/') {
            continue;
        }
        let Some(relative) = side.override_relative(filename) else {
            continue;
        };
        if let Ok(relative) =
            SafeRelativeUtf8UnixPathBuf::try_from(relative.to_string())
        {
            paths.push(relative.to_string());
        }
    }

    Ok(paths)
}

#[tracing::instrument(skip(mrpack_file))]

pub async fn remove_all_related_files(
    instance_id: String,
    mrpack_file: CreatePackFile,
) -> crate::Result<()> {
    // Updates can remove files from a locally imported or downloaded pack, so share the same reader path.
    let mut zip_reader = MrpackZipReader::new(&mrpack_file).await?;
    let pack = parse_manifest(&mut zip_reader).await?;

    crate::api::instance::edit(
        &instance_id,
        EditInstance {
            install_stage: Some(InstanceInstallStage::PackInstalling),
            ..EditInstance::default()
        },
    )
    .await?;

    // First, remove all modrinth projects by their version hashes
    // Remove all modrinth projects by their version hashes
    // We need to do a fetch to get the project ids from Modrinth
    let state = State::get().await?;
    let metadata = crate::api::instance::get(&instance_id).await?.ok_or(
        crate::ErrorKind::InputError(format!("unknown instance {instance_id}")),
    )?;
    let instance_full_path =
        crate::api::instance::get_full_path(&instance_id).await?;
    let side = PackSide::of(metadata.instance.kind);
    let all_hashes = pack
        .files
        .iter()
        .filter_map(|f| Some(f.hashes.get(&PackFileHash::Sha1)?.clone()))
        .collect::<Vec<_>>();

    // First, get project info by hash
    let file_infos = CachedEntry::get_file_many(
        &all_hashes.iter().map(|x| &**x).collect::<Vec<_>>(),
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?;

    let to_remove = file_infos
        .into_iter()
        .map(|p| p.project_id)
        .collect::<Vec<_>>();

    for file in crate::state::instances::commands::list_project_files(
        &metadata.instance.id,
        &state,
    )
    .await?
    {
        if let Some(project_id) = &file.project_id
            && to_remove.contains(project_id)
        {
            crate::state::instances::commands::remove_project(
                &metadata.instance.id,
                &file.relative_path,
                &state,
            )
            .await?;
        }
    }

    // Iterate over all Modrinth project file paths in the json, and remove them
    // (There should be few, but this removes any files the .mrpack intended as Modrinth projects but were unrecognized)
    for file in pack.files {
        if crate::state::content_store::is_managed_content_path(
            file.path.as_str(),
        ) {
            crate::state::instances::commands::remove_project(
                &instance_id,
                file.path.as_str(),
                &state,
            )
            .await?;
            continue;
        }
        match io::remove_file(instance_full_path.join(file.path.as_str())).await
        {
            Ok(_) => (),
            Err(err) if err.kind() == ErrorKind::NotFound => (),
            Err(err) => return Err(err.into()),
        }
    }

    // Iterate over each 'overrides' file and remove it
    let override_file_entries = zip_reader.entries().iter().filter(|file| {
        let filename = file.name.as_str();
        side.override_relative(filename).is_some()
            && !filename.ends_with('/')
            && is_supported_override_path(filename)
    });

    for file in override_file_entries {
        let relative_override_file_path =
            SafeRelativeUtf8UnixPathBuf::try_from(file.name.to_string())?;
        let relative_override_file_path = relative_override_file_path
            .strip_prefix("overrides")
            .or_else(|_| relative_override_file_path.strip_prefix(side.overrides_dir()))
            .context(format!("failed to strip override prefix from override file path {relative_override_file_path}"))?;
        if relative_override_file_path.as_str() == "options.txt" {
            continue;
        }
        if crate::state::content_store::is_managed_content_path(
            relative_override_file_path.as_str(),
        ) {
            crate::state::instances::commands::remove_project(
                &instance_id,
                relative_override_file_path.as_str(),
                &state,
            )
            .await?;
            continue;
        }

        // Remove this file if a corresponding one exists in the filesystem
        match io::remove_file(
            instance_full_path.join(relative_override_file_path.as_str()),
        )
        .await
        {
            Ok(_) => (),
            Err(err) if err.kind() == ErrorKind::NotFound => (),
            Err(err) => return Err(err.into()),
        }
    }

    Ok(())
}

pub(crate) async fn remove_recorded_pack_files(
    instance_id: &str,
    paths: Vec<String>,
) -> crate::Result<()> {
    let instance_full_path =
        crate::api::instance::get_full_path(instance_id).await?;
    for path in paths {
        let Ok(path) = SafeRelativeUtf8UnixPathBuf::try_from(path) else {
            continue;
        };
        if matches!(path.as_str(), "icon.png" | "options.txt")
            || crate::state::content_store::is_managed_content_path(
                path.as_str(),
            )
        {
            continue;
        }
        match io::remove_file(instance_full_path.join(path.as_str())).await {
            Ok(_) => (),
            Err(err) if err.kind() == ErrorKind::NotFound => (),
            Err(err) => return Err(err.into()),
        }
    }

    Ok(())
}

#[cfg(test)]
mod zip_reader_tests {
    use super::*;

    fn archive_bytes(contents: &[u8]) -> bytes::Bytes {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "overrides/mods/example.jar",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(contents).unwrap();
        writer.finish().unwrap().into_inner().into()
    }

    #[tokio::test]
    async fn resolves_unicode_override_names() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut options = zip::write::FullFileOptions::default();
        let mut extra = vec![1];
        extra.extend_from_slice(&0x4b8e39ef_u32.to_le_bytes());
        extra.extend_from_slice("overrides/mods/日本語.jar".as_bytes());
        options.add_extra_field(0x7075, extra, false).unwrap();
        writer.start_file("abcdef", options).unwrap();
        writer.write_all(b"payload").unwrap();
        let source =
            CreatePackFile::Bytes(writer.finish().unwrap().into_inner().into());
        let reader = MrpackZipReader::new(&source).await.unwrap();
        assert_eq!(reader.entries()[0].name, "overrides/mods/日本語.jar");
    }

    #[tokio::test]
    async fn hashes_and_extracts_memory_and_disk_archives() {
        let contents = vec![b'a'; 600_000];
        let bytes = archive_bytes(&contents);
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("pack.mrpack");
        std::fs::write(&archive_path, &bytes).unwrap();
        let expected_hash =
            sha1_smol::Sha1::from(&contents).digest().to_string();
        for source in [
            CreatePackFile::Bytes(bytes),
            CreatePackFile::Path(archive_path),
        ] {
            let mut reader = MrpackZipReader::new(&source).await.unwrap();
            assert_eq!(reader.entries()[0].name, "overrides/mods/example.jar");
            let mut reported = 0;
            let mut progress = |count| {
                reported += count;
                Ok(())
            };
            let (size, hash) =
                reader.hash_entry(0, Some(&mut progress)).await.unwrap();
            assert_eq!(size, contents.len() as u64);
            assert_eq!(reported, size);
            assert_eq!(hash, expected_hash);

            let destination = directory.path().join("output.jar");
            std::fs::write(&destination, b"previous contents").unwrap();
            let semaphore =
                crate::util::fetch::IoSemaphore(tokio::sync::Semaphore::new(1));
            assert_eq!(
                reader
                    .extract_entry(0, &destination, &semaphore, None)
                    .await
                    .unwrap(),
                (size, hash)
            );
            assert_eq!(std::fs::read(&destination).unwrap(), contents);
        }
    }

    #[tokio::test]
    async fn corrupt_entries_do_not_replace_destination() {
        let contents = b"unique stored payload for CRC validation";
        let mut bytes = archive_bytes(contents).to_vec();
        let offset = bytes
            .windows(contents.len())
            .position(|window| window == contents)
            .unwrap();
        bytes[offset] ^= 1;
        let source = CreatePackFile::Bytes(bytes.into());
        let mut reader = MrpackZipReader::new(&source).await.unwrap();
        assert!(reader.hash_entry(0, None).await.is_err());

        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("output.jar");
        std::fs::write(&destination, b"previous contents").unwrap();
        let semaphore =
            crate::util::fetch::IoSemaphore(tokio::sync::Semaphore::new(1));
        assert!(
            reader
                .extract_entry(0, &destination, &semaphore, None)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous contents");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn failed_progress_does_not_publish_extracted_entry() {
        let source = CreatePackFile::Bytes(archive_bytes(&vec![b'a'; 600_000]));
        let mut reader = MrpackZipReader::new(&source).await.unwrap();
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("output.jar");
        std::fs::write(&destination, b"previous contents").unwrap();
        let semaphore =
            crate::util::fetch::IoSemaphore(tokio::sync::Semaphore::new(1));
        let mut progress: Box<ExtractProgressFn<'_>> = Box::new(|_| {
            Box::pin(async { bail!("progress reporting stopped") })
        });
        assert!(
            reader
                .extract_entry(
                    0,
                    &destination,
                    &semaphore,
                    Some(&mut *progress)
                )
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous contents");
    }

    #[test]
    fn rejects_override_paths_that_cannot_be_installed() {
        for path in [
            "overrides/config/example.toml",
            "client-overrides/options.txt",
            "overrides/.cache/resourcefullib/README.txt",
        ] {
            assert!(is_supported_override_path(path), "{path}");
        }
        for path in [
            "overrides/CON.txt",
            "client-overrides/config/aux.json",
            "overrides/config/trailing.",
            "overrides/config/trailing ",
            "overrides/config/a:b.txt",
            "overrides/config\\example.toml",
            "overrides/../escape.txt",
        ] {
            assert!(!is_supported_override_path(path), "{path}");
        }
    }
}

#[cfg(test)]
mod pack_side_tests {
    use super::*;

    fn pack_file(env: serde_json::Value) -> PackFile {
        serde_json::from_value(serde_json::json!({
            "path": "mods/example.jar",
            "hashes": {},
            "env": env,
            "downloads": [],
            "fileSize": 1,
        }))
        .unwrap()
    }

    #[test]
    fn instance_kind_selects_the_side() {
        assert_eq!(PackSide::of(InstanceKind::Client), PackSide::Client);
        assert_eq!(PackSide::of(InstanceKind::LocalServer), PackSide::Server);
    }

    #[test]
    fn each_side_reads_shared_and_its_own_overrides() {
        let cases = [
            (
                "overrides/config/a.toml",
                Some("config/a.toml"),
                Some("config/a.toml"),
            ),
            ("client-overrides/options.txt", Some("options.txt"), None),
            (
                "server-overrides/server.properties",
                None,
                Some("server.properties"),
            ),
            ("client-overridesx/a.txt", None, None),
            ("server-overrides", None, None),
            ("mods/a.jar", None, None),
        ];
        for (name, client, server) in cases {
            assert_eq!(
                PackSide::Client.override_relative(name),
                client,
                "{name}"
            );
            assert_eq!(
                PackSide::Server.override_relative(name),
                server,
                "{name}"
            );
        }
    }

    #[test]
    fn clients_skip_client_unsupported_files() {
        let client_only = pack_file(serde_json::json!({
            "client": "required",
            "server": "unsupported",
        }));
        let server_only = pack_file(serde_json::json!({
            "client": "unsupported",
            "server": "required",
        }));
        let no_env = pack_file(serde_json::Value::Null);

        assert!(!PackSide::Client.skips(&client_only));
        assert!(PackSide::Client.skips(&server_only));
        assert!(!PackSide::Client.skips(&no_env));
        for file in [&client_only, &server_only, &no_env] {
            assert!(!PackSide::Client.installs_disabled(file));
        }
    }

    #[test]
    fn servers_install_everything_and_disable_server_unsupported_files() {
        let client_only = pack_file(serde_json::json!({
            "client": "required",
            "server": "unsupported",
        }));
        let server_only = pack_file(serde_json::json!({
            "client": "unsupported",
            "server": "required",
        }));
        let optional = pack_file(serde_json::json!({
            "client": "optional",
            "server": "optional",
        }));
        let no_env = pack_file(serde_json::Value::Null);

        for file in [&client_only, &server_only, &optional, &no_env] {
            assert!(!PackSide::Server.skips(file));
        }
        assert!(PackSide::Server.installs_disabled(&client_only));
        assert!(!PackSide::Server.installs_disabled(&server_only));
        assert!(!PackSide::Server.installs_disabled(&optional));
        assert!(!PackSide::Server.installs_disabled(&no_env));
    }

    #[test]
    fn override_paths_of_every_side_are_validated() {
        assert!(is_supported_override_path("server-overrides/config/a.toml"));
        assert!(!is_supported_override_path(
            "server-overrides/config/aux.json"
        ));
        assert!(!is_supported_override_path(
            "server-overrides/../escape.txt"
        ));
        assert!(!is_supported_override_path("other/config/a.toml"));
    }

    fn pack_archive() -> bytes::Bytes {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let manifest = serde_json::json!({
            "game": "minecraft",
            "formatVersion": 1,
            "versionId": "1.0.0",
            "name": "Example",
            "files": [{
                "path": "mods/listed.jar",
                "hashes": {},
                "env": {"client": "required", "server": "unsupported"},
                "downloads": [],
                "fileSize": 1,
            }],
            "dependencies": {"minecraft": "1.21.1"},
        });
        writer.start_file("modrinth.index.json", options).unwrap();
        writer.write_all(manifest.to_string().as_bytes()).unwrap();
        for name in [
            "overrides/config/shared.toml",
            "client-overrides/options.txt",
            "server-overrides/server.properties",
        ] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.add_directory("overrides/empty/", options).unwrap();
        writer.finish().unwrap().into_inner().into()
    }

    #[tokio::test]
    async fn instance_paths_follow_the_side() {
        let file = CreatePackFile::Bytes(pack_archive());
        assert_eq!(
            mrpack_instance_paths(&file, PackSide::Client)
                .await
                .unwrap(),
            [
                "icon.png",
                "mods/listed.jar",
                "config/shared.toml",
                "options.txt"
            ]
        );
        assert_eq!(
            mrpack_instance_paths(&file, PackSide::Server)
                .await
                .unwrap(),
            [
                "icon.png",
                "mods/listed.jar",
                "config/shared.toml",
                "server.properties"
            ]
        );
    }
}

#[cfg(test)]
mod pack_reading_tests {
    use super::*;

    fn archive(
        entries: &[(&str, &[u8], zip::CompressionMethod)],
    ) -> bytes::Bytes {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents, method) in entries {
            writer
                .start_file(
                    *name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(*method),
                )
                .unwrap();
            writer.write_all(contents).unwrap();
        }
        writer.finish().unwrap().into_inner().into()
    }

    async fn bounded(
        bytes: bytes::Bytes,
        limit: u64,
    ) -> crate::Result<Option<String>> {
        let mut reader = MrpackZipReader::new(&CreatePackFile::Bytes(bytes))
            .await
            .unwrap();
        reader.read_bounded_entry_to_string(0, limit).await
    }

    #[tokio::test]
    async fn bounded_reads_return_text_within_the_limit() {
        for method in [
            zip::CompressionMethod::Stored,
            zip::CompressionMethod::Deflated,
        ] {
            let bytes = archive(&[("a.json", b"0123456789", method)]);
            assert_eq!(
                bounded(bytes.clone(), 10).await.unwrap().as_deref(),
                Some("0123456789")
            );
            assert_eq!(bounded(bytes, 9).await.unwrap(), None, "{method:?}");
        }
        let empty = archive(&[("a.json", b"", zip::CompressionMethod::Stored)]);
        assert_eq!(bounded(empty, 0).await.unwrap().as_deref(), Some(""));
    }

    #[tokio::test]
    async fn bounded_reads_reject_invalid_utf8() {
        let bytes = archive(&[(
            "a.json",
            b"{\"ok\": \xff\xfe}",
            zip::CompressionMethod::Deflated,
        )]);
        assert_eq!(bounded(bytes, 1024).await.unwrap(), None);
    }

    /// Rewrites the uncompressed size of the only entry in both headers.
    fn declare_size(bytes: &[u8], size: u32) -> bytes::Bytes {
        let mut bytes = bytes.to_vec();
        let mut patch = |signature: &[u8; 4], offset: usize| {
            let start = bytes
                .windows(4)
                .position(|window| window == signature)
                .unwrap();
            bytes[start + offset..start + offset + 4]
                .copy_from_slice(&size.to_le_bytes());
        };
        patch(b"PK\x03\x04", 22);
        patch(b"PK\x01\x02", 24);
        bytes.into()
    }

    #[tokio::test]
    async fn a_lying_size_header_cannot_exceed_the_limit() {
        let contents = vec![b'a'; 200_000];
        let honest =
            archive(&[("a.json", &contents, zip::CompressionMethod::Deflated)]);
        let lying = declare_size(&honest, 10);
        let reader =
            MrpackZipReader::new(&CreatePackFile::Bytes(lying.clone()))
                .await
                .unwrap();
        assert_eq!(reader.entries()[0].size, 10);
        let result = bounded(lying, 1024).await;
        assert!(
            !matches!(&result, Ok(Some(_))),
            "read past the limit: {:?}",
            result.map(|value| value.map(|text| text.len()))
        );
    }

    #[test]
    fn modrinth_ids_come_from_cdn_urls() {
        assert_eq!(
            modrinth_ids_from_url(
                "https://cdn.modrinth.com/data/AAAA/versions/BBBB/a.jar"
            ),
            Some(("AAAA".to_string(), Some("BBBB".to_string())))
        );
        assert_eq!(
            modrinth_ids_from_url("https://cdn.modrinth.com/data/AAAA/a.jar"),
            Some(("AAAA".to_string(), None))
        );
        assert_eq!(
            modrinth_ids_from_url(
                "https://cdn.modrinth.com/data/AAAA/versions//a.jar"
            ),
            Some(("AAAA".to_string(), None))
        );
        assert_eq!(
            modrinth_ids_from_url("https://cdn.modrinth.com/data//x"),
            None
        );
        assert_eq!(
            modrinth_ids_from_url("https://example.com/files/a.jar"),
            None
        );
        assert_eq!(modrinth_ids_from_url("https://example.com/data"), None);
    }

    fn pack_with_files() -> bytes::Bytes {
        let index = serde_json::json!({
            "game": "minecraft",
            "formatVersion": 1,
            "versionId": "1.0.0",
            "name": "Example",
            "files": [
                {
                    "path": "mods/a.jar",
                    "hashes": {"sha1": "ABC", "sha512": "DEF"},
                    "downloads": ["https://cdn.modrinth.com/data/AAAA/versions/BBBB/a.jar"],
                    "fileSize": 1,
                },
                {
                    "path": "mods/client.jar",
                    "hashes": {"sha1": "c"},
                    "env": {"client": "required", "server": "unsupported"},
                    "downloads": ["https://example.com/client.jar"],
                    "fileSize": 1,
                },
                {
                    "path": "mods/server.jar",
                    "hashes": {"sha1": "s"},
                    "env": {"client": "unsupported", "server": "required"},
                    "downloads": [],
                    "fileSize": 1,
                },
                {
                    "path": "mods/unhashed.jar",
                    "hashes": {},
                    "downloads": [],
                    "fileSize": 1,
                },
            ],
            "dependencies": {"minecraft": "1.21.1"},
        })
        .to_string();
        let stored = zip::CompressionMethod::Stored;
        archive(&[
            ("modrinth.index.json", index.as_bytes(), stored),
            ("overrides/config/x.toml", b"shared x", stored),
            ("client-overrides/config/x.toml", b"client x", stored),
            ("client-overrides/options.txt", b"options", stored),
            ("server-overrides/server.properties", b"motd=x", stored),
        ])
    }

    fn sha1(contents: &str) -> String {
        sha1_smol::Sha1::from(contents).digest().to_string()
    }

    #[tokio::test]
    async fn declarations_list_each_side_with_hashes_and_ids() {
        let file = CreatePackFile::Bytes(pack_with_files());
        let mut client = read_pack(&file, PackSide::Client).await.unwrap();
        assert_eq!(client.pack.name, "Example");
        let declared = client.declarations().await.unwrap();
        let summary = |declared: &[DeclaredFile]| {
            declared
                .iter()
                .map(|file| {
                    (
                        file.relative_path.clone(),
                        file.kind,
                        file.sha1.clone(),
                        file.side_unsupported,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            summary(&declared),
            [
                (
                    "config/x.toml".to_string(),
                    DeclaredFileKind::Override,
                    sha1("client x"),
                    false
                ),
                (
                    "mods/a.jar".to_string(),
                    DeclaredFileKind::Content,
                    "abc".to_string(),
                    false
                ),
                (
                    "mods/client.jar".to_string(),
                    DeclaredFileKind::Content,
                    "c".to_string(),
                    false
                ),
                (
                    "options.txt".to_string(),
                    DeclaredFileKind::Override,
                    sha1("options"),
                    false
                ),
            ]
        );
        let modrinth = &declared[1];
        assert_eq!(modrinth.sha512.as_deref(), Some("def"));
        assert_eq!(modrinth.project_id.as_deref(), Some("AAAA"));
        assert_eq!(modrinth.version_id.as_deref(), Some("BBBB"));
        assert_eq!(declared[2].project_id, None);

        let mut server = read_pack(&file, PackSide::Server).await.unwrap();
        assert_eq!(
            summary(&server.declarations().await.unwrap()),
            [
                (
                    "config/x.toml".to_string(),
                    DeclaredFileKind::Override,
                    sha1("shared x"),
                    false
                ),
                (
                    "mods/a.jar".to_string(),
                    DeclaredFileKind::Content,
                    "abc".to_string(),
                    false
                ),
                (
                    "mods/client.jar".to_string(),
                    DeclaredFileKind::Content,
                    "c".to_string(),
                    true
                ),
                (
                    "mods/server.jar".to_string(),
                    DeclaredFileKind::Content,
                    "s".to_string(),
                    false
                ),
                (
                    "server.properties".to_string(),
                    DeclaredFileKind::Override,
                    sha1("motd=x"),
                    false
                ),
            ]
        );
    }

    #[tokio::test]
    async fn packs_without_a_minecraft_index_are_refused() {
        let stored = zip::CompressionMethod::Stored;
        let no_index = archive(&[("overrides/a.txt", b"a", stored)]);
        assert!(
            read_pack(&CreatePackFile::Bytes(no_index), PackSide::Client)
                .await
                .is_err()
        );
        let other_game = serde_json::json!({
            "game": "terraria",
            "formatVersion": 1,
            "versionId": "1",
            "name": "x",
            "files": [],
            "dependencies": {},
        })
        .to_string();
        let other_game =
            archive(&[("modrinth.index.json", other_game.as_bytes(), stored)]);
        assert!(
            read_pack(&CreatePackFile::Bytes(other_game), PackSide::Client)
                .await
                .is_err()
        );
    }
}
