//! Local Minecraft servers: instances that run a dedicated server process on
//! this machine instead of the game client
use crate::ErrorKind;
use crate::event::InstancePayloadType;
use crate::event::emit::emit_instance;
use crate::install::DisabledClientOnlyContent;
use crate::install::model::LocalServerCopyPlan;
use crate::install::{InstallJobSnapshot, InstallPhaseDetails, InstallPhaseId};
use crate::install::{InstallProgress, InstallProgressReporter};
use crate::launcher::hooks::{
    HookEnvironment, HookVariables, build_hook_java_args,
};
use crate::launcher::server::{ensure_supported_loader, resolve_server_launch};
use crate::state::content_store::{FileContent, content_file_path};
use crate::state::instances::adapters::sqlite::{content_rows, instance_rows};
use crate::state::instances::commands::{
    ContentOrigin, InstallContent, install_stored_file,
};
use crate::state::{
    IconConfig, InstanceKind, InstanceLaunchContext, LocalServerStatus,
    ModLoader, ProjectType, ServerHooks, SideType, State,
};
use crate::util::fetch;
use crate::util::io::{OpenMode, open_no_follow};
use anyhow::{Context, bail};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod access;
mod icon;
mod properties;
mod shared_address;
pub use access::{
    AccessBannedIp, AccessBannedPlayer, AccessListAdd, AccessListKind,
    AccessListRemove, AccessOp, AccessPlayer, LocalServerAccessLists,
    access_add, access_remove, get_access_lists,
};
pub use icon::{get_icon, remove_icon, set_icon};
pub use properties::{ServerProperties, ServerPropertiesWrite, ServerProperty};
pub(crate) use shared_address::read_shared_address;
pub use shared_address::{get_shared_address, set_shared_address};

const EULA_FILE_NAME: &str = "eula.txt";

/// Largest server file, such as `eula.txt` or `server.properties`, that is
/// read.
const MAX_SERVER_FILE_BYTES: u64 = 1024 * 1024;

/// Folders copied verbatim when a client instance is duplicated as a server.
const COPIED_FOLDERS: [&str; 1] = ["config"];

/// What is never copied when a client instance is duplicated as a server.
const SKIPPED_CATEGORIES: [&str; 6] = [
    "resource_packs",
    "shader_packs",
    "screenshots",
    "saves",
    "game_options",
    "other_client_files",
];

/// Folder the server loads a world from when `level-name` is not set.
const DEFAULT_LEVEL_NAME: &str = "world";

/// Most content paths one request may enable.
const MAX_ENABLE_PATHS: usize = 4096;

#[derive(Serialize, Clone, Debug)]
pub struct LocalServerDuplicate {
    pub job: InstallJobSnapshot,
    /// Content paths of the source instance that are copied to the server.
    pub included_content: Vec<String>,
    /// Copied mods that are installed disabled because their project does
    /// not support servers. The job snapshot carries the same list.
    pub disabled_client_only: Vec<DisabledClientOnlyContent>,
    /// Copied content whose server support could not be verified, for
    /// example files that are not from Modrinth. It stays enabled.
    pub unknown_metadata: Vec<String>,
    /// Resource packs and shaders of the source instance that are not copied.
    pub skipped_content: Vec<String>,
    /// Folders copied as they are.
    pub copied_folders: Vec<String>,
    /// Kinds of client data that are never copied.
    pub skipped_categories: Vec<String>,
}

async fn local_server_context(
    instance_id: &str,
    state: &State,
) -> crate::Result<InstanceLaunchContext> {
    let context =
        crate::state::instances::commands::get_instance_launch_context(
            instance_id,
            &state.pool,
        )
        .await?
        .ok_or(ErrorKind::InputError("unknown instance".to_string()))?;
    match context.instance.kind {
        InstanceKind::LocalServer => Ok(context),
        InstanceKind::Client => bail!(ErrorKind::NotLocalServer),
    }
}

async fn local_server_dir(
    instance_id: &str,
    state: &State,
) -> crate::Result<PathBuf> {
    let context = local_server_context(instance_id, state).await?;
    Ok(state
        .directories
        .instances_dir()
        .join(context.instance.path))
}

/// Reads a file directly inside the server folder without following links
/// the server could have planted. `None` when it does not exist.
async fn read_server_file(
    server_dir: PathBuf,
    file_name: &'static str,
) -> crate::Result<Option<String>> {
    Ok(read_server_file_bytes(server_dir, file_name)
        .await?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// Reads the raw bytes of a server file, like [`read_server_file`].
async fn read_server_file_bytes(
    server_dir: PathBuf,
    file_name: &'static str,
) -> crate::Result<Option<Vec<u8>>> {
    let path = server_dir.join(file_name);
    let contents = tokio::task::spawn_blocking(move || {
        match open_no_follow(&server_dir, Path::new(file_name), OpenMode::Read)
        {
            Ok(file) => {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(
                    &mut std::io::Read::take(file, MAX_SERVER_FILE_BYTES + 1),
                    &mut bytes,
                )?;
                Ok(Some(bytes))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    })
    .await?
    .map_err(|error| crate::util::io::IOError::with_path(error, &path))?;

    if contents
        .as_ref()
        .is_some_and(|bytes| bytes.len() as u64 > MAX_SERVER_FILE_BYTES)
    {
        bail!(ErrorKind::LocalServerFileTooLarge {
            file: file_name.to_string(),
            max_bytes: MAX_SERVER_FILE_BYTES,
        });
    }
    Ok(contents)
}

/// Starts creating a local server instance through an install job.
pub async fn create(
    name: String,
    game_version: String,
    loader: ModLoader,
    loader_version: Option<String>,
    icon_path: Option<String>,
    icon_config: Option<IconConfig>,
) -> crate::Result<InstallJobSnapshot> {
    ensure_supported_loader(loader)?;
    let name = name.trim().to_string();
    if name.is_empty() {
        bail!(ErrorKind::InputError("a server needs a name".to_string()));
    }
    crate::install::runner::create_local_server_instance(
        name,
        game_version,
        loader,
        loader_version,
        icon_path,
        icon_config,
    )
    .await
}

/// Starts the server process of an installed local server instance.
#[tracing::instrument]
pub async fn start(instance_id: &str) -> crate::Result<LocalServerStatus> {
    let state = State::get().await?;
    let context = local_server_context(instance_id, &state).await?;
    if crate::state::get_instance(instance_id, &state.pool)
        .await?
        .is_some_and(|metadata| metadata.launch_blocked)
    {
        bail!(ErrorKind::InputError(
            "this instance has been quarantined".to_string(),
        ));
    }

    let server_dir = state
        .directories
        .instances_dir()
        .join(&context.instance.path);
    if !eula_accepted(server_dir).await? {
        bail!(ErrorKind::LocalServerEulaNotAccepted);
    }

    let settings = crate::state::Settings::get(&state.pool).await?;
    let overrides = &context.launch_overrides;
    let java_args = overrides
        .extra_launch_args
        .clone()
        .unwrap_or(settings.extra_launch_args);
    let env = overrides
        .custom_env_vars
        .clone()
        .unwrap_or(settings.custom_env_vars);
    let memory = overrides.memory.unwrap_or(settings.memory);

    let launch = {
        let _runtime_lease =
            state.content_store.runtime_cache_lock.read().await;
        resolve_server_launch(&context, &java_args, &memory, &state).await?
    };
    if state.local_servers.is_active(instance_id) {
        bail!(ErrorKind::LocalServerAlreadyRunning);
    }

    let hook = |instance_hook: &Option<String>,
                global_hook: &Option<String>| {
        instance_hook
            .clone()
            .or_else(|| global_hook.clone())
            .filter(|command| !command.is_empty())
    };
    let pre_launch =
        hook(&overrides.hooks.pre_launch, &settings.hooks.pre_launch);
    let wrapper = hook(&overrides.hooks.wrapper, &settings.hooks.wrapper);
    let post_exit = hook(&overrides.hooks.post_exit, &settings.hooks.post_exit);
    let hook_environment =
        if pre_launch.is_some() || wrapper.is_some() || post_exit.is_some() {
            Some(HookEnvironment::from_current_env(
                &env,
                HookVariables {
                    instance_name: context.instance.name.clone(),
                    instance_id: context.instance.path.clone(),
                    instance_dir: crate::util::io::canonicalize(
                        &launch.working_dir,
                    )?
                    .to_string_lossy()
                    .to_string(),
                    java_path: launch.java.path.clone(),
                    java_args: build_hook_java_args(
                        &java_args,
                        memory,
                        &launch.java,
                    ),
                },
            ))
        } else {
            None
        };
    let expand = |command: Option<String>| {
        command
            .map(|command| {
                hook_environment
                    .as_ref()
                    .map_or(command.clone(), |env| env.expand(&command))
            })
            .filter(|command| !command.is_empty())
    };
    let env = hook_environment
        .as_ref()
        .map_or(env, |hook_environment| hook_environment.injected_envs());

    let wrapper = expand(wrapper)
        .map(|command| {
            shlex::split(&command)
                .filter(|parts| !parts.is_empty())
                .ok_or_else(|| {
                    ErrorKind::LauncherError(format!(
                        "invalid wrapper command {command}"
                    ))
                })
        })
        .transpose()?;

    state
        .local_servers
        .start(
            instance_id,
            launch,
            env,
            ServerHooks {
                pre_launch: expand(pre_launch),
                wrapper,
                post_exit: expand(post_exit),
            },
            Arc::clone(&state),
        )
        .await
}

/// Sends `stop` and waits for the server to exit, killing it after a timeout.
#[tracing::instrument]
pub async fn stop(instance_id: &str) -> crate::Result<LocalServerStatus> {
    let state = State::get().await?;
    state.local_servers.stop(instance_id).await
}

#[tracing::instrument]
pub async fn kill(instance_id: &str) -> crate::Result<LocalServerStatus> {
    let state = State::get().await?;
    state.local_servers.kill(instance_id).await
}

/// Stops every running local server before the app exits: each gets `stop`,
/// then is killed if it doesn't exit in time. No server starts afterwards.
/// Does nothing when the app state was never initialized.
#[tracing::instrument]
pub async fn stop_all_for_exit() {
    if let Some(state) = State::get_if_initialized() {
        state.local_servers.stop_all().await;
    }
}

/// Writes one console command to the server's standard input.
#[tracing::instrument(skip(command))]
pub async fn send_command(
    instance_id: &str,
    command: &str,
) -> crate::Result<()> {
    let command = command.trim();
    if command.is_empty() || command.contains(['\n', '\r']) {
        bail!(ErrorKind::InputError(
            "a server command must be a single non-empty line".to_string(),
        ));
    }
    let state = State::get().await?;
    state.local_servers.send_command(instance_id, command).await
}

/// Last known status of a server; `Stopped` when it was not started in this
/// session.
pub async fn get_status(instance_id: &str) -> crate::Result<LocalServerStatus> {
    let state = State::get().await?;
    Ok(state.local_servers.status(instance_id))
}

/// Last known status of every local server started during this session.
pub async fn list_statuses() -> crate::Result<Vec<LocalServerStatus>> {
    let state = State::get().await?;
    Ok(state.local_servers.all_statuses())
}

async fn eula_accepted(server_dir: PathBuf) -> crate::Result<bool> {
    Ok(read_server_file(server_dir, EULA_FILE_NAME)
        .await?
        .is_some_and(|contents| {
            contents.lines().any(|line| {
                line.trim()
                    .strip_prefix("eula")
                    .map(str::trim_start)
                    .and_then(|rest| rest.strip_prefix('='))
                    .is_some_and(|value| {
                        value.trim().eq_ignore_ascii_case("true")
                    })
            })
        }))
}

/// Whether `eula.txt` in the server folder contains `eula=true`.
pub async fn get_eula_accepted(instance_id: &str) -> crate::Result<bool> {
    let state = State::get().await?;
    eula_accepted(local_server_dir(instance_id, &state).await?).await
}

/// Records that the user accepted the Minecraft EULA for this server.
pub async fn accept_eula(instance_id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    let contents = format!(
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted in Saikinth on {}\neula=true\n",
        chrono::Utc::now().to_rfc3339()
    );
    fetch::write_atomic(
        &server_dir.join(EULA_FILE_NAME),
        contents.as_bytes(),
        &state.io_semaphore,
    )
    .await
}

/// The server's `server.properties`, or Minecraft's defaults for the common
/// keys when the file does not exist yet. Repeated keys are reported once,
/// with the value that takes effect.
pub async fn get_properties(
    instance_id: &str,
) -> crate::Result<ServerProperties> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    Ok(
        match read_server_file(server_dir, properties::FILE_NAME).await? {
            Some(contents) => ServerProperties {
                exists: true,
                properties: properties::read(&contents),
            },
            None => ServerProperties {
                exists: false,
                properties: properties::defaults(),
            },
        },
    )
}

/// Replaces the server properties with `properties`, keeping comments and
/// the order of existing keys. Keys left out are removed. A running server
/// gets a changed whitelist switch through its console right away; other
/// changes need a restart.
pub async fn set_properties(
    instance_id: &str,
    properties: Vec<ServerProperty>,
) -> crate::Result<ServerPropertiesWrite> {
    properties::validate(&properties)?;
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    let files_guard =
        state.local_servers.lock_files_if_stopped(instance_id).await;
    let existing =
        read_server_file(server_dir.clone(), properties::FILE_NAME).await?;
    let rendered = properties::render(existing.as_deref(), &properties);
    if existing.as_deref() == Some(rendered.as_str()) {
        return Ok(ServerPropertiesWrite {
            properties: properties::read(&rendered),
            restart_required: false,
        });
    }
    if files_guard.is_some() {
        write_properties(&server_dir, &rendered, &state).await?;
        return Ok(ServerPropertiesWrite {
            properties: properties::read(&rendered),
            restart_required: false,
        });
    }

    let before = existing
        .as_deref()
        .map(properties::read)
        .unwrap_or_default();
    let after = properties::read(&rendered);
    let whitelist = properties::whitelist_enabled(&after);
    let rendered = if whitelist != properties::whitelist_enabled(&before)
        && !state.local_servers.is_stopping(instance_id)
    {
        switch_whitelist(instance_id, &server_dir, whitelist, &state).await?;
        let rewritten =
            read_server_file(server_dir.clone(), properties::FILE_NAME).await?;
        properties::render(rewritten.as_deref(), &properties)
    } else {
        rendered
    };
    write_properties(&server_dir, &rendered, &state).await?;

    let others_changed = !properties::without_whitelist(&before)
        .eq(properties::without_whitelist(&after));
    Ok(ServerPropertiesWrite {
        properties: properties::read(&rendered),
        restart_required: others_changed
            && state.local_servers.is_active(instance_id),
    })
}

async fn write_properties(
    server_dir: &Path,
    rendered: &str,
    state: &State,
) -> crate::Result<()> {
    fetch::write_atomic(
        &server_dir.join(properties::FILE_NAME),
        rendered.as_bytes(),
        &state.io_semaphore,
    )
    .await
}

/// Sends `whitelist on|off` to the running server and waits for it to save
/// `server.properties`, which it rewrites from the properties it loaded at
/// start. The caller writes the wanted properties over that rewrite.
async fn switch_whitelist(
    instance_id: &str,
    server_dir: &Path,
    enabled: bool,
    state: &State,
) -> crate::Result<()> {
    let path = server_dir.join(properties::FILE_NAME);
    let before = access::fingerprint(&path).await;
    let command = if enabled {
        "whitelist on"
    } else {
        "whitelist off"
    };
    tracing::info!(enabled, "switching local server whitelist...");
    match state.local_servers.send_command(instance_id, command).await {
        Ok(()) => {}
        Err(error)
            if crate::error::error_kinds(&error).any(|kind| {
                matches!(kind, ErrorKind::LocalServerNotRunning)
            }) =>
        {
            return Ok(());
        }
        Err(error) => {
            tracing::warn!(
                error_kind = crate::error_code(&error),
                %error,
                "switching local server whitelist failed."
            );
            return Err(error);
        }
    }

    let deadline = std::time::Instant::now() + access::CONSOLE_APPLY_TIMEOUT;
    let mut last_seen = before;
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(access::CONSOLE_APPLY_POLL).await;
        let current = access::fingerprint(&path).await;
        if current != before && current == last_seen {
            tracing::info!(enabled, "local server whitelist switched.");
            return Ok(());
        }
        last_seen = current;
    }
    tracing::warn!(
        error_kind = "launcher_error",
        timeout_ms = access::CONSOLE_APPLY_TIMEOUT.as_millis() as u64,
        "local server did not save its properties in time."
    );
    Ok(())
}

/// Starts creating a local server from a client instance, copying its game
/// version, loader, mods, data packs and config. Mods whose project does not
/// support servers are copied disabled.
pub async fn duplicate_from_instance(
    source_instance_id: &str,
    name: Option<String>,
) -> crate::Result<LocalServerDuplicate> {
    let state = State::get().await?;
    let source = crate::state::get_instance(source_instance_id, &state.pool)
        .await?
        .ok_or(ErrorKind::InputError("unknown instance".to_string()))?;
    source.instance.kind.ensure_client()?;
    ensure_supported_loader(source.applied_content_set.loader)?;

    let files = crate::state::instances::commands::sync_content_files(
        source_instance_id,
        &state,
    )
    .await?;
    let entries = match &source.instance.applied_content_set_id {
        Some(content_set_id) => {
            content_rows::get_content_entries(content_set_id, &state.pool)
                .await?
        }
        None => Vec::new(),
    };
    let project_ids = files
        .iter()
        .filter_map(|file| {
            entries
                .iter()
                .find(|entry| {
                    entry.file_id.as_deref() == Some(file.id.as_str())
                })
                .and_then(|entry| entry.project_id.clone())
                .map(|project_id| (file.id.clone(), project_id))
        })
        .collect::<HashMap<_, _>>();
    let ids = project_ids
        .values()
        .map(String::as_str)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let projects = match crate::cache::get_project_many(&ids, None).await {
        Ok(projects) => projects
            .into_iter()
            .map(|project| (project.id.clone(), project))
            .collect::<HashMap<_, _>>(),
        Err(error) => {
            tracing::warn!(
                error_kind = crate::error_code(&error),
                %error,
                count = ids.len(),
                "looking up server support of copied content failed."
            );
            HashMap::new()
        }
    };

    let ServerContentPlan {
        included_content,
        disabled_client_only,
        unknown_metadata,
        skipped_content,
    } = classify_server_content(&files, |file| {
        project_ids
            .get(&file.id)
            .and_then(|project_id| projects.get(project_id))
            .map(|project| ServerSupport {
                project_id: &project.id,
                name: &project.title,
                server_side: &project.server_side,
            })
    });

    let copied_folders = COPIED_FOLDERS
        .iter()
        .map(|folder| (*folder).to_string())
        .collect::<Vec<_>>();
    let job = crate::install::runner::duplicate_instance_as_local_server(
        source_instance_id.to_string(),
        name,
        LocalServerCopyPlan {
            content_paths: included_content.clone(),
            copied_folders: copied_folders.clone(),
            disabled_client_only: disabled_client_only.clone(),
        },
    )
    .await?;

    Ok(LocalServerDuplicate {
        job,
        included_content,
        disabled_client_only,
        unknown_metadata,
        skipped_content,
        copied_folders,
        skipped_categories: SKIPPED_CATEGORIES
            .iter()
            .map(|category| (*category).to_string())
            .collect(),
    })
}

/// Enables content of a local server, such as the client-only mods it was
/// installed with. Paths are content paths with or without `.disabled`.
/// Stops at the first path that cannot be enabled; earlier paths stay
/// enabled. Returns the new path of every enabled file.
pub async fn enable_content(
    instance_id: &str,
    paths: Vec<String>,
) -> crate::Result<Vec<String>> {
    if paths.len() > MAX_ENABLE_PATHS {
        bail!(ErrorKind::InputError(format!(
            "at most {MAX_ENABLE_PATHS} files can be enabled at once"
        )));
    }
    let state = State::get().await?;
    local_server_context(instance_id, &state).await?;

    let mut enabled = Vec::with_capacity(paths.len());
    let mut result = Ok(());
    for path in &paths {
        match crate::state::instances::commands::toggle_disable_project(
            instance_id,
            path,
            Some(true),
            &state,
        )
        .await
        {
            Ok(new_path) => enabled.push(new_path),
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }
    if !enabled.is_empty()
        && let Err(error) =
            emit_instance(instance_id, InstancePayloadType::Edited).await
    {
        tracing::warn!(
            error_kind = crate::error_code(&error),
            %error,
            "emitting enabled server content failed."
        );
    }
    result.map(|()| enabled)
}

/// `level-name` from the server properties, the folder of the world the
/// server loads.
async fn level_name(server_dir: PathBuf) -> crate::Result<String> {
    let name = read_server_file(server_dir, properties::FILE_NAME)
        .await?
        .and_then(|contents| {
            properties::read(&contents)
                .into_iter()
                .find(|property| property.key == "level-name")
                .map(|property| property.value.trim().to_string())
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_LEVEL_NAME.to_string());
    if crate::state::content_store::validate_relative(&name).is_err() {
        bail!(ErrorKind::InvalidServerProperty {
            key: "level-name".to_string(),
            reason: "must be a folder inside the server".to_string(),
        });
    }
    Ok(name)
}

/// Modrinth metadata of a content file, as far as server support goes.
struct ServerSupport<'a> {
    project_id: &'a str,
    name: &'a str,
    server_side: &'a SideType,
}

/// How the content of a client instance is copied to a new server.
#[derive(Debug, Default, PartialEq)]
struct ServerContentPlan {
    included_content: Vec<String>,
    disabled_client_only: Vec<DisabledClientOnlyContent>,
    unknown_metadata: Vec<String>,
    skipped_content: Vec<String>,
}

/// Copies mods and data packs, skips resource packs and shaders, and
/// disables enabled mods whose project does not support servers. Content
/// without metadata stays enabled.
fn classify_server_content<'a>(
    files: &[crate::state::instances::InstanceFile],
    support: impl Fn(
        &crate::state::instances::InstanceFile,
    ) -> Option<ServerSupport<'a>>,
) -> ServerContentPlan {
    let mut plan = ServerContentPlan::default();
    for file in files.iter().filter(|file| !file.missing) {
        let path = content_file_path(file);
        let project_type =
            ProjectType::get_from_parent_folder(&file.relative_path);
        match project_type {
            Some(ProjectType::Mod | ProjectType::DataPack) => {}
            Some(ProjectType::ResourcePack | ProjectType::ShaderPack)
            | None => {
                plan.skipped_content.push(path);
                continue;
            }
        }
        let support = support(file);
        match support.as_ref().map(|support| support.server_side) {
            Some(SideType::Unsupported) => {
                if file.enabled && project_type == Some(ProjectType::Mod) {
                    plan.disabled_client_only.push(DisabledClientOnlyContent {
                        path: file.relative_path.clone(),
                        project_id: support
                            .as_ref()
                            .map(|support| support.project_id.to_string()),
                        name: support
                            .as_ref()
                            .map(|support| support.name.to_string()),
                    });
                }
            }
            Some(SideType::Required | SideType::Optional) => {}
            Some(SideType::Unknown) | None => {
                plan.unknown_metadata.push(path.clone());
            }
        }
        plan.included_content.push(path);
    }
    plan
}

/// Copies the planned content and folders from the source instance into a
/// freshly created local server instance. Data packs go to the world folder,
/// where the server loads them from.
pub(crate) async fn copy_server_content(
    instance_id: &str,
    source_instance_id: &str,
    plan: &LocalServerCopyPlan,
    reporter: InstallProgressReporter,
    state: &State,
) -> crate::Result<()> {
    let _lease = state.content_store.lease().await;
    let source =
        instance_rows::get_instance_by_id(source_instance_id, &state.pool)
            .await?
            .ok_or(ErrorKind::InputError(
                "unknown source instance".to_string(),
            ))?;
    let target = instance_rows::get_instance_by_id(instance_id, &state.pool)
        .await?
        .ok_or(ErrorKind::InputError(
            "unknown destination instance".to_string(),
        ))?;
    if crate::state::instance_has_running_process(&source.id, state).await? {
        bail!(ErrorKind::InputError(
            "stop the source instance before duplicating it".to_string(),
        ));
    }

    let source_dir = state.directories.instances_dir().join(&source.path);
    let level_name =
        level_name(state.directories.instances_dir().join(&target.path))
            .await?;
    let client_only = plan
        .disabled_client_only
        .iter()
        .map(|content| content.path.as_str())
        .collect::<HashSet<_>>();
    let wanted = plan
        .content_paths
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let files = crate::state::instances::commands::sync_content_files(
        &source.id, state,
    )
    .await?
    .into_iter()
    .filter(|file| {
        !file.missing && wanted.contains(content_file_path(file).as_str())
    })
    .collect::<Vec<_>>();
    let entries = match &source.applied_content_set_id {
        Some(content_set_id) => {
            content_rows::get_content_entries(content_set_id, &state.pool)
                .await?
        }
        None => Vec::new(),
    };

    let mut folder_files = Vec::new();
    for folder in plan
        .copied_folders
        .iter()
        .filter(|folder| COPIED_FOLDERS.contains(&folder.as_str()))
    {
        let folder_path = source_dir.join(folder);
        let is_dir = tokio::fs::symlink_metadata(&folder_path)
            .await
            .is_ok_and(|metadata| metadata.is_dir());
        if is_dir {
            folder_files.extend(
                crate::pack::import::get_all_subfiles(&folder_path, false)
                    .await?,
            );
        }
    }

    let total = (files.len() + folder_files.len()) as u64;
    let mut done = 0;
    let report = async |done: u64| {
        reporter
            .update(
                InstallPhaseId::PreparingInstance,
                Some(InstallProgress {
                    current: done,
                    total,
                    secondary: None,
                }),
                InstallPhaseDetails::Empty,
            )
            .await
    };

    for file in &files {
        let on_disk = content_file_path(file);
        let project_type =
            ProjectType::get_from_parent_folder(&file.relative_path)
                .filter(|project_type| {
                    matches!(
                        project_type,
                        ProjectType::Mod | ProjectType::DataPack
                    )
                })
                .ok_or(ErrorKind::InputError(format!(
                    "{on_disk} cannot be copied to a server"
                )))?;
        if project_type == ProjectType::DataPack {
            let destination = state
                .content_store
                .instance_path(&target.path, &format!("{level_name}/{on_disk}"))
                .await?;
            fetch::copy(
                &source_dir.join(&on_disk),
                &destination,
                &state.io_semaphore,
            )
            .await
            .context(format!("copying {on_disk} to the server world"))?;
            done += 1;
            report(done).await?;
            continue;
        }
        let stored_file = match state.content_store.file_content(file).await? {
            FileContent::Stored { stored_file, .. } => stored_file,
            FileContent::Unmanaged => {
                state
                    .content_store
                    .store_file(&source_dir.join(&on_disk))
                    .await?
            }
            FileContent::Damaged(_) => {
                bail!(ErrorKind::InputError(format!(
                    "repair {} before duplicating this instance",
                    file.relative_path
                )));
            }
        };
        let entry = entries
            .iter()
            .find(|entry| entry.file_id.as_deref() == Some(file.id.as_str()));
        install_stored_file(
            instance_id,
            InstallContent {
                requested_path: &file.relative_path,
                stored_file: &stored_file,
                project_type,
                source_kind: entry
                    .map_or(crate::state::ContentSourceKind::Local, |entry| {
                        entry.source_kind
                    }),
                origin: entry
                    .and_then(|entry| {
                        entry
                            .project_id
                            .as_deref()
                            .zip(entry.version_id.as_deref())
                    })
                    .map(|(project_id, version_id)| ContentOrigin {
                        project_id,
                        version_id,
                    }),
                enabled_override: Some(
                    file.enabled
                        && !client_only.contains(file.relative_path.as_str()),
                ),
                previous_path: None,
            },
            state,
        )
        .await?;
        done += 1;
        report(done).await?;
    }

    for source_file in folder_files {
        let metadata = tokio::fs::symlink_metadata(&source_file).await?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            tracing::warn!(
                path = %source_file.display(),
                "Skipping a link or special file while copying server config"
            );
        } else {
            let relative = source_file
                .strip_prefix(&source_dir)?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let destination = state
                .content_store
                .instance_path(&target.path, &relative)
                .await?;
            fetch::copy(&source_file, &destination, &state.io_semaphore)
                .await
                .context(format!("copying {relative} to the server"))?;
        }
        done += 1;
        report(done).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::instances::InstanceFile;

    fn file(id: &str, relative_path: &str, enabled: bool) -> InstanceFile {
        InstanceFile {
            id: id.to_string(),
            instance_id: "source".to_string(),
            relative_path: relative_path.to_string(),
            file_name: relative_path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
            enabled,
            sha1: String::new(),
            size: 0,
            missing: false,
            added_at: chrono::Utc::now(),
            modified_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn duplicate_disables_enabled_client_only_mods() {
        let unsupported = SideType::Unsupported;
        let required = SideType::Required;
        let optional = SideType::Optional;
        let unknown = SideType::Unknown;
        let mut missing = file("missing", "mods/missing.jar", true);
        missing.missing = true;
        let files = vec![
            file("client-only", "mods/zoom.jar", true),
            file("client-only-off", "mods/minimap.jar", false),
            file("server", "mods/lithium.jar", true),
            file("optional", "mods/optional.jar", true),
            file("unknown-side", "mods/unknown.jar", true),
            file("local", "mods/local.jar", true),
            file("datapack", "datapacks/client-only.zip", true),
            file("resourcepack", "resourcepacks/faithful.zip", true),
            file("shader", "shaderpacks/bsl.zip", true),
            missing,
        ];
        let plan = classify_server_content(&files, |file| {
            let (project_id, name, server_side) = match file.id.as_str() {
                "client-only" => ("AAAA", "Zoom", &unsupported),
                "client-only-off" => ("BBBB", "Minimap", &unsupported),
                "server" => ("CCCC", "Lithium", &required),
                "optional" => ("DDDD", "Optional", &optional),
                "unknown-side" => ("EEEE", "Unknown", &unknown),
                "datapack" => ("FFFF", "Client pack", &unsupported),
                _ => return None,
            };
            Some(ServerSupport {
                project_id,
                name,
                server_side,
            })
        });

        assert_eq!(
            plan,
            ServerContentPlan {
                included_content: vec![
                    "mods/zoom.jar".to_string(),
                    "mods/minimap.jar.disabled".to_string(),
                    "mods/lithium.jar".to_string(),
                    "mods/optional.jar".to_string(),
                    "mods/unknown.jar".to_string(),
                    "mods/local.jar".to_string(),
                    "datapacks/client-only.zip".to_string(),
                ],
                disabled_client_only: vec![DisabledClientOnlyContent {
                    path: "mods/zoom.jar".to_string(),
                    project_id: Some("AAAA".to_string()),
                    name: Some("Zoom".to_string()),
                }],
                unknown_metadata: vec![
                    "mods/unknown.jar".to_string(),
                    "mods/local.jar".to_string(),
                ],
                skipped_content: vec![
                    "resourcepacks/faithful.zip".to_string(),
                    "shaderpacks/bsl.zip".to_string(),
                ],
            }
        );
    }

    #[test]
    fn only_client_instances_pass_the_client_guard() {
        InstanceKind::Client.ensure_client().unwrap();
        let error = InstanceKind::LocalServer.ensure_client().unwrap_err();
        assert_eq!(crate::error_code(&error), "not_supported_for_local_server");
    }

    #[tokio::test]
    async fn eula_needs_an_explicit_true() {
        let server = tempfile::tempdir().unwrap();
        assert!(!eula_accepted(server.path().to_path_buf()).await.unwrap());
        for (contents, accepted) in [
            ("#comment\neula=false\n", false),
            ("eula=true\n", true),
            ("# eula=true\neula = TRUE\n", true),
            ("eula=truthy\n", false),
            ("#eula=true\n", false),
        ] {
            std::fs::write(server.path().join(EULA_FILE_NAME), contents)
                .unwrap();
            assert_eq!(
                eula_accepted(server.path().to_path_buf()).await.unwrap(),
                accepted,
                "{contents:?}"
            );
        }
    }

    #[tokio::test]
    async fn server_files_are_size_capped() {
        let server = tempfile::tempdir().unwrap();
        let path = server.path().join(properties::FILE_NAME);
        std::fs::write(&path, vec![b'#'; MAX_SERVER_FILE_BYTES as usize])
            .unwrap();
        assert_eq!(
            read_server_file(
                server.path().to_path_buf(),
                properties::FILE_NAME
            )
            .await
            .unwrap()
            .map(|contents| contents.len()),
            Some(MAX_SERVER_FILE_BYTES as usize)
        );

        std::fs::write(&path, vec![b'#'; MAX_SERVER_FILE_BYTES as usize + 1])
            .unwrap();
        let error = read_server_file(
            server.path().to_path_buf(),
            properties::FILE_NAME,
        )
        .await
        .unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_file_too_large");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn server_files_do_not_follow_links() {
        let server = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(outside.path(), "eula=true\n").unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            server.path().join(EULA_FILE_NAME),
        )
        .unwrap();
        assert!(
            read_server_file(server.path().to_path_buf(), EULA_FILE_NAME)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn level_name_defaults_to_world_and_stays_inside() {
        let server = tempfile::tempdir().unwrap();
        let level = || level_name(server.path().to_path_buf());
        assert_eq!(level().await.unwrap(), "world");

        let path = server.path().join(properties::FILE_NAME);
        std::fs::write(&path, "level-name=\n").unwrap();
        assert_eq!(level().await.unwrap(), "world");

        std::fs::write(&path, "level-name=old\nlevel-name= survival \n")
            .unwrap();
        assert_eq!(level().await.unwrap(), "survival");

        for unsafe_name in ["../outside", "/abs", "a/../b", "C:\\\\x"] {
            std::fs::write(&path, format!("level-name={unsafe_name}\n"))
                .unwrap();
            let error = level().await.unwrap_err();
            assert_eq!(
                crate::error_code(&error),
                "invalid_server_property",
                "{unsafe_name}"
            );
        }
    }
}
