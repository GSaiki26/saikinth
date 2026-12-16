//! Installing and building the launch command for local Minecraft servers
use super::download;
use super::server_installer::{
    LoaderArtifact, LoaderServerArgs, run_installer,
};
use crate::data::ModLoader;
use crate::event::InstancePayloadType;
use crate::event::emit::emit_instance;
use crate::install::{
    InstallErrorContext, InstallPhaseDetails, InstallPhaseId,
    InstallProgressReporter,
};
use crate::state::{
    InstanceInstallStage, InstanceLaunchContext, JavaVersion, MemorySettings,
};
use crate::util::{fetch, io};
use crate::{ErrorKind, State};
use anyhow::{Context, bail};
use minecraft_meta_manifest as d;
use minecraft_meta_manifest::minecraft::Library;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

/// Java options the launcher sets to start a server, which user Java
/// arguments may not override.
const SERVER_MANAGED_JVM_ARGUMENTS: &[&str] = &[
    "-cp",
    "-classpath",
    "--class-path",
    "-jar",
    "-p",
    "--module-path",
    "--upgrade-module-path",
    "-m",
    "--module",
    "-Dfabric.gameJarPath",
];
const FABRIC_CLIENT_MAIN_CLASS_SUFFIX: &str = "KnotClient";
const FABRIC_SERVER_MAIN_CLASS_SUFFIX: &str = "KnotServer";

/// How an installed local server is launched, written at install time so
/// starting a server needs no network access.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LocalServerLaunchSpec {
    java_major: u32,
    /// `None` runs the server jar directly with `-jar`.
    main_class: Option<String>,
    /// Library paths relative to the shared libraries directory.
    libraries: Vec<String>,
    /// Forge and NeoForge release whose installer set up the server folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    installed_loader: Option<LoaderArtifact>,
}

/// Everything needed to spawn a local server process.
pub(crate) struct LocalServerLaunch {
    pub java_path: PathBuf,
    pub java: JavaVersion,
    pub working_dir: PathBuf,
    pub args: Vec<String>,
}

/// Verifies the loader is one local servers can be installed with.
pub(crate) fn ensure_supported_loader(loader: ModLoader) -> crate::Result<()> {
    match loader {
        ModLoader::Vanilla
        | ModLoader::Fabric
        | ModLoader::Forge
        | ModLoader::NeoForge => Ok(()),
        ModLoader::Quilt => {
            bail!(ErrorKind::LocalServerUnsupportedLoader { loader })
        }
    }
}

fn version_jar_id(game_version: &str, loader_version: Option<&str>) -> String {
    loader_version.map_or_else(
        || game_version.to_string(),
        |loader_version| format!("{game_version}-{loader_version}"),
    )
}

fn launch_spec_path(state: &State, version_jar: &str) -> PathBuf {
    state
        .directories
        .version_dir(version_jar)
        .join(format!("{version_jar}-server-launch.json"))
}

/// Installs the dedicated server side of the instance's game version and loader.
pub(crate) fn install_local_server<'a>(
    context: &'a InstanceLaunchContext,
    repairing: bool,
    reporter: Option<InstallProgressReporter>,
    state: &'a State,
) -> Pin<Box<dyn Future<Output = crate::Result<()>> + Send + 'a>> {
    Box::pin(install_local_server_inner(
        context, repairing, reporter, state,
    ))
}

async fn install_local_server_inner(
    context: &InstanceLaunchContext,
    repairing: bool,
    reporter: Option<InstallProgressReporter>,
    state: &State,
) -> crate::Result<()> {
    let instance = &context.instance;
    ensure_supported_loader(context.applied_content_set.loader)?;

    let _runtime_lease = state.content_store.runtime_cache_lock.read().await;
    let previous_install_stage = instance.install_stage;

    crate::state::instances::commands::set_instance_install_stage(
        &instance.id,
        InstanceInstallStage::MinecraftInstalling,
        &state.pool,
    )
    .await?;
    emit_instance(&instance.id, InstancePayloadType::Edited).await?;

    let result = Box::pin(install_server_files(
        context,
        repairing,
        reporter.as_ref(),
        state,
    ))
    .await;

    match &result {
        Ok(()) if reporter.is_none() => {
            crate::state::instances::commands::set_instance_install_stage(
                &instance.id,
                InstanceInstallStage::Installed,
                &state.pool,
            )
            .await?;
            emit_instance(&instance.id, InstancePayloadType::Edited).await?;
        }
        Ok(()) => {}
        Err(error) => {
            tracing::warn!(
                instance_id = %instance.id,
                error_kind = crate::error_code(error),
                %error,
                "Local server install failed"
            );
            if let Err(error) =
                crate::state::instances::commands::set_instance_install_stage(
                    &instance.id,
                    previous_install_stage,
                    &state.pool,
                )
                .await
            {
                tracing::error!(
                    instance_id = %instance.id,
                    error_kind = crate::error_code(&error),
                    %error,
                    "Failed to restore local server install stage"
                );
            } else if let Err(error) =
                emit_instance(&instance.id, InstancePayloadType::Edited).await
            {
                tracing::error!(
                    instance_id = %instance.id,
                    error_kind = crate::error_code(&error),
                    %error,
                    "Failed to emit restored local server install stage"
                );
            }
        }
    }

    result
}

async fn install_server_files(
    context: &InstanceLaunchContext,
    repairing: bool,
    reporter: Option<&InstallProgressReporter>,
    state: &State,
) -> crate::Result<()> {
    let instance = &context.instance;
    let content_set = &context.applied_content_set;
    let phase_details = InstallPhaseDetails::Minecraft {
        game_version: content_set.game_version.clone(),
        loader: content_set.loader,
    };

    if let Some(reporter) = reporter {
        reporter
            .update(
                InstallPhaseId::ResolvingMinecraft,
                None,
                phase_details.clone(),
            )
            .await?;
    }
    let (minecraft, version_index) =
        super::resolve_minecraft_manifest(&content_set.game_version, state)
            .await?;
    let version = &minecraft.versions[version_index];
    let minecraft_updated = version_index
        <= minecraft
            .versions
            .iter()
            .position(|x| x.id == "22w16a")
            .unwrap_or(0);

    if content_set.loader != ModLoader::Vanilla
        && let Some(reporter) = reporter
    {
        reporter
            .update(
                InstallPhaseId::ResolvingLoader,
                None,
                phase_details.clone(),
            )
            .await?;
    }
    let mut loader_version = super::get_loader_version_from_profile(
        &content_set.game_version,
        content_set.loader,
        content_set.loader_version.as_deref(),
        &state.directories,
    )
    .await?;
    if content_set.loader != ModLoader::Vanilla && loader_version.is_none() {
        loader_version = super::get_loader_version_from_profile(
            &content_set.game_version,
            content_set.loader,
            Some("stable"),
            &state.directories,
        )
        .await?;
        crate::state::instances::commands::set_applied_content_set_loader_version(
            &instance.id,
            loader_version.as_ref().map(|x| x.id.as_str()),
            &state.pool,
        )
        .await?;
    }
    if content_set.loader != ModLoader::Vanilla && loader_version.is_none() {
        bail!(ErrorKind::NoLoaderVersion {
            loader: content_set.loader,
        });
    }

    let version_info = download::download_version_info(
        state,
        version,
        loader_version.as_ref(),
        Some(repairing),
        None,
        reporter,
    )
    .await?;

    let java_version =
        super::prepare_install_java(context, &version_info, reporter, state)
            .await?;

    let (main_class, libraries, installed_loader) =
        match (content_set.loader, &loader_version) {
            (ModLoader::Fabric, Some(loader_version)) => {
                let profile: d::profile::ProfileMetadata = fetch::fetch_json(
                    Method::GET,
                    loader_version.url.as_str(),
                    None,
                    None,
                    None,
                    &state.api_semaphore,
                    &state.pool,
                )
                .await
                .context(format!(
                    "fetching loader {} server metadata",
                    loader_version.id
                ))?;
                let (main_class, libraries) =
                    fabric_server_launch(profile, &content_set.game_version)?;
                (main_class, libraries, None)
            }
            (loader @ (ModLoader::Forge | ModLoader::NeoForge), Some(_)) => (
                None,
                Vec::new(),
                Some(LoaderArtifact::from_libraries(
                    loader,
                    &version_info.libraries,
                )?),
            ),
            (ModLoader::Vanilla, _) => (None, Vec::new(), None),
            (
                loader @ (ModLoader::Fabric
                | ModLoader::Forge
                | ModLoader::NeoForge),
                None,
            ) => bail!(ErrorKind::NoLoaderVersion { loader }),
            (loader @ ModLoader::Quilt, _) => {
                bail!(ErrorKind::LocalServerUnsupportedLoader { loader })
            }
        };

    if let Some(reporter) = reporter {
        reporter
            .update(
                InstallPhaseId::DownloadingMinecraft,
                None,
                phase_details.clone(),
            )
            .await?;
    }
    let server_jar = download::download_server_files(
        state,
        &content_set.game_version,
        &version_info,
        &libraries,
        &java_version.architecture,
        repairing,
        minecraft_updated,
        reporter.cloned(),
        phase_details.clone(),
    )
    .await?;

    if let Some(artifact) = &installed_loader {
        let server_dir = state.directories.instances_dir().join(&instance.path);
        let installer =
            artifact.installer_path(&state.directories.libraries_dir());
        let installer_url = artifact.installer_url();
        download::download_loader_installer(
            state,
            &installer_url,
            &installer,
            repairing,
            InstallErrorContext::new("download server installer")
                .minecraft_version(content_set.game_version.clone())
                .loader(content_set.loader.as_str().to_string())
                .target_path(installer.display().to_string())
                .build(),
        )
        .await?;

        if repairing || artifact.server_args(&server_dir).await?.is_none() {
            if let Some(reporter) = reporter {
                reporter
                    .update(
                        InstallPhaseId::RunningLoaderProcessors,
                        None,
                        phase_details,
                    )
                    .await?;
            }
            run_installer(
                content_set.loader,
                Path::new(&java_version.path),
                &installer,
                &server_dir,
                &instance.id,
                crate::install::control::current_job_canceled(),
            )
            .await?;
            if artifact.server_args(&server_dir).await?.is_none() {
                bail!(ErrorKind::LocalServerInstallerFailed {
                    loader: content_set.loader,
                    reason: "it finished without creating the server files"
                        .to_string(),
                });
            }
        }
    }

    let library_paths = libraries
        .iter()
        .filter(|library| library.include_in_classpath)
        .map(|library| d::util::get_path_from_artifact(&library.name))
        .collect::<crate::Result<Vec<_>>>()?;
    let spec = LocalServerLaunchSpec {
        java_major: super::get_recommended_java_major_version(&version_info),
        main_class,
        libraries: library_paths,
        installed_loader,
    };
    let version_jar = version_jar_id(
        &content_set.game_version,
        loader_version.as_ref().map(|it| it.id.as_str()),
    );
    let spec_path = launch_spec_path(state, &version_jar);
    fetch::write_atomic(
        &spec_path,
        &serde_json::to_vec(&spec)?,
        &state.io_semaphore,
    )
    .await
    .context(format!(
        "writing server launch metadata to {}",
        spec_path.display()
    ))?;

    let protocol_version =
        super::read_protocol_version_from_jar(server_jar).await?;
    crate::state::instances::commands::set_applied_content_set_protocol_version(
        &instance.id,
        protocol_version,
        &state.pool,
    )
    .await?;

    Ok(())
}

/// Server main class and libraries from a Fabric loader profile. The
/// libraries are side-agnostic; only the Knot entry point differs.
fn fabric_server_launch(
    profile: d::profile::ProfileMetadata,
    game_version: &str,
) -> crate::Result<(Option<String>, Vec<Library>)> {
    let client_main = profile.main_class.as_deref().unwrap_or_default();
    let Some(package) =
        client_main.strip_suffix(FABRIC_CLIENT_MAIN_CLASS_SUFFIX)
    else {
        bail!(ErrorKind::LauncherError(format!(
            "unexpected Fabric main class {client_main}"
        )));
    };
    let main_class = format!("{package}{FABRIC_SERVER_MAIN_CLASS_SUFFIX}");
    let libraries = profile
        .libraries
        .into_iter()
        .map(|mut library| {
            library.name = library
                .name
                .replace(d::profile::DUMMY_REPLACE_STRING, game_version);
            library
        })
        .collect();

    Ok((Some(main_class), libraries))
}

/// Java arguments of a server start: `@user_jvm_args.txt` of Forge and
/// NeoForge first so the launcher's memory and Java arguments override it,
/// then the entry point of the loader or the server jar, then `nogui`.
fn server_command_args(
    memory_max: u32,
    java_major: u32,
    java_args: &[String],
    loader_args: Option<LoaderServerArgs>,
    main_class: Option<String>,
    server_jar: &Path,
    libraries: &[PathBuf],
) -> crate::Result<Vec<String>> {
    let mut args = Vec::with_capacity(java_args.len() + 8);
    let loader_launch = loader_args.map(|loader_args| {
        args.extend(loader_args.user_jvm_args);
        loader_args.launch
    });
    args.push(format!("-Xmx{memory_max}M"));
    if java_major >= super::args::MIN_JAVA_FOR_BASE64_INTRINSICS_FLAG {
        args.push(super::args::DISABLE_BASE64_INTRINSICS.to_string());
    }
    args.extend(java_args.iter().filter(|arg| !arg.is_empty()).cloned());
    match (loader_launch, main_class) {
        (Some(loader_launch), _) => args.extend(loader_launch),
        (None, Some(main_class)) => {
            args.push(format!(
                "-Dfabric.gameJarPath={}",
                server_jar.to_string_lossy()
            ));
            args.push("-cp".to_string());
            args.push(
                std::env::join_paths(libraries)
                    .context("building server classpath")?
                    .to_string_lossy()
                    .into_owned(),
            );
            args.push(main_class);
        }
        (None, None) => {
            args.push("-jar".to_string());
            args.push(server_jar.to_string_lossy().into_owned());
        }
    }
    args.push("nogui".to_string());
    Ok(args)
}

/// Rejects Java arguments that conflict with how the launcher starts a
/// server: the class path, jar, module and argument files it passes.
fn validate_server_java_args(java_args: &[String]) -> crate::Result<()> {
    for argument in java_args.iter().filter(|arg| !arg.is_empty()) {
        let name = argument
            .find(['=', ':'])
            .map_or(argument.as_str(), |separator| &argument[..separator]);
        if argument.starts_with('@')
            || SERVER_MANAGED_JVM_ARGUMENTS.contains(&name)
        {
            bail!(ErrorKind::LauncherError(format!(
                "Java argument `{argument}` overrides a launcher-managed option"
            )));
        }
    }
    Ok(())
}

/// Resolves the command that starts an installed local server.
pub(crate) async fn resolve_server_launch(
    context: &InstanceLaunchContext,
    java_args: &[String],
    memory: &MemorySettings,
    state: &State,
) -> crate::Result<LocalServerLaunch> {
    let instance = &context.instance;
    let content_set = &context.applied_content_set;
    ensure_supported_loader(content_set.loader)?;
    validate_server_java_args(java_args)?;

    match instance.install_stage {
        InstanceInstallStage::Installed => {}
        InstanceInstallStage::MinecraftInstalling
        | InstanceInstallStage::PackInstalling => {
            bail!(ErrorKind::LauncherError(
                "instance is still installing".to_string()
            ));
        }
        InstanceInstallStage::PackInstalled
        | InstanceInstallStage::NotInstalled => {
            bail!(ErrorKind::LauncherError(
                "instance is not installed; start an install job first"
                    .to_string()
            ));
        }
    }

    let loader_version = match content_set.loader {
        ModLoader::Vanilla => None,
        loader => Some(
            content_set
                .loader_version
                .as_deref()
                .ok_or(ErrorKind::NoLoaderVersion { loader })?,
        ),
    };
    let version_jar = version_jar_id(&content_set.game_version, loader_version);
    let spec_path = launch_spec_path(state, &version_jar);
    let missing_files = || {
        ErrorKind::LauncherError(
            "server files are missing; repair this instance".to_string(),
        )
    };
    let spec_bytes = io::read(&spec_path).await.context(missing_files())?;
    let spec: LocalServerLaunchSpec = serde_json::from_slice(&spec_bytes)
        .context(format!(
            "parsing server launch metadata {}",
            spec_path.display()
        ))?;

    let working_dir = state.directories.instances_dir().join(&instance.path);
    let server_jar =
        download::server_jar_path(state, &content_set.game_version);
    let libraries_dir = state.directories.libraries_dir();
    let libraries = spec
        .libraries
        .iter()
        .map(|path| libraries_dir.join(path))
        .collect::<Vec<_>>();
    let loader_args = match &spec.installed_loader {
        Some(artifact) => Some(
            artifact
                .server_args(&working_dir)
                .await?
                .ok_or_else(missing_files)?,
        ),
        None => {
            if !server_jar.is_file()
                || libraries.iter().any(|path| !path.is_file())
            {
                bail!(missing_files());
            }
            None
        }
    };

    let java = match context.launch_overrides.java_path.as_deref() {
        Some(java_path) => crate::api::jre::check_jre(PathBuf::from(java_path))
            .await
            .ok(),
        None => None,
    };
    let java = match java {
        Some(java) => java,
        None => {
            let java = JavaVersion::get(spec.java_major, &state.pool)
                .await?
                .ok_or(ErrorKind::LauncherError(
                    "missing correct java installation".to_string(),
                ))?;
            crate::api::jre::check_jre(PathBuf::from(&java.path))
                .await
                .context(format!("checking Java at {}", java.path))?
        }
    };

    let args = server_command_args(
        memory.maximum,
        java.parsed_version,
        java_args,
        loader_args,
        spec.main_class,
        &server_jar,
        &libraries,
    )?;

    Ok(LocalServerLaunch {
        java_path: PathBuf::from(&java.path),
        java,
        working_dir,
        args,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    fn rejected(args: &[&str]) -> Option<String> {
        validate_server_java_args(&strings(args))
            .err()
            .map(|error| match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::LauncherError(message)) => message.clone(),
                other => panic!("unexpected error {other:?}"),
            })
    }

    #[test]
    fn allows_memory_and_tuning_arguments() {
        assert_eq!(
            rejected(&[
                "-Xmx8G",
                "-Xms2G",
                "-XX:+UseG1GC",
                "-Dlog4j2.formatMsgNoLookups=true",
                "-javaagent:profiler.jar",
                "",
            ]),
            None
        );
    }

    #[test]
    fn rejects_launcher_managed_arguments_in_every_form() {
        for argument in [
            "-cp",
            "-classpath",
            "--class-path",
            "--class-path=libs/*",
            "-jar",
            "-p",
            "--module-path",
            "--module-path=mods",
            "--upgrade-module-path",
            "-m",
            "--module",
            "--module=net.example/Main",
            "-Dfabric.gameJarPath=/tmp/server.jar",
            "-Dfabric.gameJarPath:/tmp/server.jar",
            "@user_jvm_args.txt",
            "@libraries/net/minecraftforge/forge/1.20.1-47.4.29/unix_args.txt",
        ] {
            let message = rejected(&["-Xmx2G", argument])
                .unwrap_or_else(|| panic!("{argument} was accepted"));
            assert!(message.contains(argument), "{message}");
        }
    }

    #[test]
    fn vanilla_runs_the_server_jar() {
        let args = server_command_args(
            4096,
            21,
            &strings(&["-XX:+UseG1GC", ""]),
            None,
            None,
            Path::new("server.jar"),
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            strings(&[
                "-Xmx4096M",
                super::super::args::DISABLE_BASE64_INTRINSICS,
                "-XX:+UseG1GC",
                "-jar",
                "server.jar",
                "nogui",
            ])
        );
    }

    #[test]
    fn base64_flag_only_on_java_17_and_newer() {
        let args = server_command_args(
            1024,
            8,
            &[],
            None,
            None,
            Path::new("server.jar"),
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            strings(&["-Xmx1024M", "-jar", "server.jar", "nogui"])
        );
    }

    #[test]
    fn fabric_runs_knot_with_the_game_jar_and_classpath() {
        let libraries = vec![PathBuf::from("a.jar"), PathBuf::from("b.jar")];
        let args = server_command_args(
            2048,
            17,
            &strings(&["-Dfoo=bar"]),
            None,
            Some("net.fabricmc.loader.impl.launch.knot.KnotServer".to_string()),
            Path::new("server.jar"),
            &libraries,
        )
        .unwrap();
        let classpath = std::env::join_paths(&libraries)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            args,
            vec![
                "-Xmx2048M".to_string(),
                super::super::args::DISABLE_BASE64_INTRINSICS.to_string(),
                "-Dfoo=bar".to_string(),
                "-Dfabric.gameJarPath=server.jar".to_string(),
                "-cp".to_string(),
                classpath,
                "net.fabricmc.loader.impl.launch.knot.KnotServer".to_string(),
                "nogui".to_string(),
            ]
        );
    }

    #[test]
    fn forge_user_jvm_args_come_before_launcher_arguments() {
        let args = server_command_args(
            6144,
            17,
            &strings(&["-XX:+UseZGC"]),
            Some(LoaderServerArgs {
                user_jvm_args: Some("@user_jvm_args.txt".to_string()),
                launch: strings(&[
                    "@libraries/net/minecraftforge/forge/1.20.1-47.4.29/unix_args.txt",
                ]),
            }),
            None,
            Path::new("server.jar"),
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            strings(&[
                "@user_jvm_args.txt",
                "-Xmx6144M",
                super::super::args::DISABLE_BASE64_INTRINSICS,
                "-XX:+UseZGC",
                "@libraries/net/minecraftforge/forge/1.20.1-47.4.29/unix_args.txt",
                "nogui",
            ])
        );
    }

    #[test]
    fn legacy_forge_runs_its_jar_without_user_jvm_args() {
        let args = server_command_args(
            2048,
            8,
            &[],
            Some(LoaderServerArgs {
                user_jvm_args: None,
                launch: strings(&["-jar", "forge-1.12.2-14.23.5.2864.jar"]),
            }),
            Some("ignored.Main".to_string()),
            Path::new("server.jar"),
            &[],
        )
        .unwrap();
        assert_eq!(
            args,
            strings(&[
                "-Xmx2048M",
                "-jar",
                "forge-1.12.2-14.23.5.2864.jar",
                "nogui",
            ])
        );
    }

    #[test]
    fn only_quilt_is_unsupported() {
        for loader in [
            ModLoader::Vanilla,
            ModLoader::Fabric,
            ModLoader::Forge,
            ModLoader::NeoForge,
        ] {
            ensure_supported_loader(loader).unwrap();
        }
        let error = ensure_supported_loader(ModLoader::Quilt).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::LocalServerUnsupportedLoader {
                loader: ModLoader::Quilt
            })
        ));
        assert_eq!(
            crate::error_code(&error),
            "local_server_unsupported_loader"
        );
    }

    #[test]
    fn version_jar_ids_match_the_client_layout() {
        assert_eq!(version_jar_id("1.21.1", None), "1.21.1");
        assert_eq!(version_jar_id("1.21.1", Some("0.16.9")), "1.21.1-0.16.9");
    }

    fn fabric_profile(main_class: &str) -> d::profile::ProfileMetadata {
        serde_json::from_value(serde_json::json!({
            "id": "fabric-loader-0.16.9-1.21.1",
            "inheritsFrom": "1.21.1",
            "releaseTime": "2024-11-01T00:00:00+00:00",
            "time": "2024-11-01T00:00:00+00:00",
            "mainClass": main_class,
            "type": "release",
            "libraries": [
                {"name": "net.fabricmc:fabric-loader:0.16.9"},
                {"name": format!("net.fabricmc:intermediary:{}", d::profile::DUMMY_REPLACE_STRING)},
            ],
        }))
        .unwrap()
    }

    #[test]
    fn fabric_profile_becomes_a_knot_server_launch() {
        let (main_class, libraries) = fabric_server_launch(
            fabric_profile("net.fabricmc.loader.impl.launch.knot.KnotClient"),
            "1.21.1",
        )
        .unwrap();
        assert_eq!(
            main_class.as_deref(),
            Some("net.fabricmc.loader.impl.launch.knot.KnotServer")
        );
        let names = libraries
            .iter()
            .map(|library| library.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "net.fabricmc:fabric-loader:0.16.9",
                "net.fabricmc:intermediary:1.21.1"
            ]
        );
    }

    #[test]
    fn unexpected_fabric_main_class_is_an_error() {
        assert!(
            fabric_server_launch(fabric_profile("com.example.Main"), "1.21.1")
                .is_err()
        );
    }
}
