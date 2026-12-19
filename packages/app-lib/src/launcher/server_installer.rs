//! Running the official Forge and NeoForge installers for local servers
use crate::ErrorKind;
use crate::data::ModLoader;
use crate::state::emit_console_line;
use crate::util::io::{OpenMode, open_no_follow};
use anyhow::bail;
use minecraft_meta_manifest::minecraft::Library;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

/// Longest an installer may run; it downloads and patches the game.
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const KILL_TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const INSTALLER_LOG_PATH: [&str; 2] = ["logs", "server-installer.log"];
const USER_JVM_ARGS_FILE: &str = "user_jvm_args.txt";
/// Installer output lines shown on the console when the installer fails.
const FAILURE_TAIL_LINES: usize = 50;
const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/";
const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const ARGS_FILE: &str = "win_args.txt";
#[cfg(not(windows))]
const ARGS_FILE: &str = "unix_args.txt";

/// Maven artifact of a Forge or NeoForge release, whose installer sets up
/// the server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LoaderArtifact {
    group: String,
    artifact: String,
    version: String,
}

impl LoaderArtifact {
    /// Finds the loader artifact among the libraries of its launcher
    /// profile, e.g. `net.minecraftforge:forge:1.20.1-47.4.29:universal`.
    pub(crate) fn from_libraries(
        loader: ModLoader,
        libraries: &[Library],
    ) -> crate::Result<Self> {
        let accepted: &[(&str, &str)] = match loader {
            ModLoader::Forge => &[("net.minecraftforge", "forge")],
            ModLoader::NeoForge => {
                &[("net.neoforged", "neoforge"), ("net.neoforged", "forge")]
            }
            ModLoader::Vanilla | ModLoader::Fabric | ModLoader::Quilt => {
                bail!(ErrorKind::LocalServerUnsupportedLoader { loader })
            }
        };
        libraries
            .iter()
            .find_map(|library| {
                let mut parts = library.name.split(':');
                let group = parts.next()?;
                let artifact = parts.next()?;
                let version = parts.next()?.split('@').next()?;
                (accepted.contains(&(group, artifact))
                    && !version.is_empty()
                    && version.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric()
                            || matches!(byte, b'.' | b'-' | b'_' | b'+')
                    })
                    && !version.starts_with('.'))
                .then(|| Self {
                    group: group.to_string(),
                    artifact: artifact.to_string(),
                    version: version.to_string(),
                })
            })
            .ok_or_else(|| {
                ErrorKind::LocalServerInstallerFailed {
                    loader,
                    reason: "the loader profile does not name its release"
                        .to_string(),
                }
                .into()
            })
    }

    fn maven(&self) -> &'static str {
        if self.group == "net.minecraftforge" {
            FORGE_MAVEN
        } else {
            NEOFORGE_MAVEN
        }
    }

    /// Maven directory of this release, e.g.
    /// `net/minecraftforge/forge/1.20.1-47.4.29`.
    fn directory(&self) -> String {
        format!(
            "{}/{}/{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version
        )
    }

    fn installer_file(&self) -> String {
        format!(
            "{}/{}-{}-installer.jar",
            self.directory(),
            self.artifact,
            self.version
        )
    }

    /// Installer jar on the loader's official maven; its SHA-1 checksum is
    /// published next to it with a `.sha1` suffix.
    pub(crate) fn installer_url(&self) -> String {
        format!("{}{}", self.maven(), self.installer_file())
    }

    /// Where the installer is cached, in the shared libraries directory.
    pub(crate) fn installer_path(&self, libraries_dir: &Path) -> PathBuf {
        libraries_dir.join(self.installer_file())
    }

    /// Arguments that start the installed server from `server_dir`: the
    /// argument files of modern releases, or the server jar of releases
    /// before Minecraft 1.17. `None` when the installer has not run.
    pub(crate) async fn server_args(
        &self,
        server_dir: &Path,
    ) -> crate::Result<Option<LoaderServerArgs>> {
        let args_file = format!("libraries/{}/{ARGS_FILE}", self.directory());
        if is_file(&server_dir.join(&args_file)).await? {
            let user_jvm_args =
                is_file(&server_dir.join(USER_JVM_ARGS_FILE)).await?;
            return Ok(Some(LoaderServerArgs {
                user_jvm_args: user_jvm_args
                    .then(|| format!("@{USER_JVM_ARGS_FILE}")),
                launch: vec![format!("@{args_file}")],
            }));
        }

        for jar in [
            format!("{}-{}.jar", self.artifact, self.version),
            format!("{}-{}-universal.jar", self.artifact, self.version),
        ] {
            if is_file(&server_dir.join(&jar)).await? {
                return Ok(Some(LoaderServerArgs {
                    user_jvm_args: None,
                    launch: vec!["-jar".to_string(), jar],
                }));
            }
        }
        Ok(None)
    }
}

/// Launch arguments of an installed Forge or NeoForge server.
pub(crate) struct LoaderServerArgs {
    /// `@user_jvm_args.txt`, placed before the launcher's memory and Java
    /// arguments so those win.
    pub(crate) user_jvm_args: Option<String>,
    /// The argument file with the main class, or `-jar <server jar>`.
    pub(crate) launch: Vec<String>,
}

async fn is_file(path: &Path) -> crate::Result<bool> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => {
            Err(crate::util::io::IOError::with_path(error, path).into())
        }
    }
}

/// Runs `java -jar <installer> --installServer <server_dir>`. Its output
/// goes to `logs/server-installer.log`; the console only shows the start,
/// the outcome and, on failure, the last lines of output.
#[tracing::instrument(skip(java, installer, server_dir, canceled))]
pub(crate) async fn run_installer(
    loader: ModLoader,
    java: &Path,
    installer: &Path,
    server_dir: &Path,
    instance_id: &str,
    canceled: impl Future<Output = ()>,
) -> crate::Result<()> {
    let loader_name = loader.as_str();
    emit_console_line(
        instance_id,
        &format!("installing {loader_name} server..."),
    );
    tracing::info!("running server installer...");

    let tail = Arc::new(std::sync::Mutex::new(VecDeque::with_capacity(
        FAILURE_TAIL_LINES,
    )));
    let result = run_installer_process(
        loader, java, installer, server_dir, &tail, canceled,
    )
    .await;

    match &result {
        Ok(()) => {
            tracing::info!("server installer finished.");
            emit_console_line(
                instance_id,
                &format!("{loader_name} server installed."),
            );
        }
        Err(error) => {
            tracing::warn!(
                error_kind = crate::error_code(error),
                %error,
                "server installer failed."
            );
            emit_console_line(
                instance_id,
                &format!("{loader_name} server install failed: {error}"),
            );
            let tail = std::mem::take(
                &mut *tail.lock().unwrap_or_else(|error| error.into_inner()),
            );
            for line in tail {
                emit_console_line(instance_id, &line);
            }
        }
    }
    result
}

async fn run_installer_process(
    loader: ModLoader,
    java: &Path,
    installer: &Path,
    server_dir: &Path,
    tail: &OutputTail,
    canceled: impl Future<Output = ()>,
) -> crate::Result<()> {
    let failed = |reason: String| ErrorKind::LocalServerInstallerFailed {
        loader,
        reason,
    };
    let log_file = open_log(server_dir.to_path_buf()).await;

    let mut command = Command::new(java);
    command
        .arg("-jar")
        .arg(installer)
        .arg("--installServer")
        .arg(server_dir)
        .current_dir(server_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    let mut child = command.spawn().map_err(|error| {
        failed(format!("Java could not be started: {error}"))
    })?;
    let readers =
        [
            child.stdout.take().map(|stdout| {
                spawn_reader(stdout, log_file.clone(), tail.clone())
            }),
            child.stderr.take().map(|stderr| {
                spawn_reader(stderr, log_file.clone(), tail.clone())
            }),
        ];

    let outcome: crate::Result<std::io::Result<std::process::ExitStatus>> = tokio::select! {
        status = tokio::time::timeout(INSTALLER_TIMEOUT, child.wait()) => {
            status.map_err(|_| {
                failed(format!(
                    "it did not finish within {} minutes",
                    INSTALLER_TIMEOUT.as_secs() / 60
                ))
                .into()
            })
        }
        () = canceled => Err(crate::install::control::canceled_error()),
    };
    if outcome.is_err() {
        if let Err(error) = child.start_kill() {
            tracing::warn!(
                error_kind = "local_server_installer_failed",
                %error,
                "killing server installer failed."
            );
        }
        if tokio::time::timeout(KILL_TIMEOUT, child.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                error_kind = "local_server_installer_failed",
                "killed server installer did not exit."
            );
        }
    }
    for mut reader in readers.into_iter().flatten() {
        if tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, &mut reader)
            .await
            .is_err()
        {
            reader.abort();
            tracing::warn!(
                error_kind = "local_server_installer_failed",
                "server installer output did not finish."
            );
        }
    }

    let status = outcome?.map_err(|error| {
        failed(format!("waiting for the installer failed: {error}"))
    })?;
    if !status.success() {
        bail!(failed(format!(
            "it exited with {status}; see logs/server-installer.log"
        )));
    }
    Ok(())
}

async fn open_log(server_dir: PathBuf) -> Option<Arc<Mutex<tokio::fs::File>>> {
    let opened = tokio::task::spawn_blocking(move || {
        open_no_follow(
            &server_dir,
            &PathBuf::from_iter(INSTALLER_LOG_PATH),
            OpenMode::Truncate,
        )
    })
    .await;
    match opened {
        Ok(Ok(file)) => {
            Some(Arc::new(Mutex::new(tokio::fs::File::from_std(file))))
        }
        Ok(Err(error)) => {
            tracing::warn!(
                error_kind = "filesystem_error",
                %error,
                "opening server installer log failed."
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                error_kind = "internal_error",
                %error,
                "opening server installer log failed."
            );
            None
        }
    }
}

/// The most recent installer output lines, shared by both output streams.
type OutputTail = Arc<std::sync::Mutex<VecDeque<String>>>;

fn spawn_reader<R>(
    reader: R,
    log_file: Option<Arc<Mutex<tokio::fs::File>>>,
    tail: OutputTail,
) -> tokio::task::JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        let mut buf = Vec::new();
        let mut log_write_failed = false;
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    let line = line.trim_end_matches(['\r', '\n']);
                    if let Some(log_file) = &log_file
                        && !log_write_failed
                    {
                        let mut file = log_file.lock().await;
                        let written = async {
                            file.write_all(line.as_bytes()).await?;
                            file.write_all(b"\n").await
                        }
                        .await;
                        if let Err(error) = written {
                            log_write_failed = true;
                            tracing::warn!(
                                error_kind = "filesystem_error",
                                %error,
                                "writing server installer log failed."
                            );
                        }
                    }
                    let mut tail =
                        tail.lock().unwrap_or_else(|error| error.into_inner());
                    if tail.len() == FAILURE_TAIL_LINES {
                        tail.pop_front();
                    }
                    tail.push_back(line.to_string());
                }
                Err(error) => {
                    tracing::warn!(
                        error_kind = "filesystem_error",
                        %error,
                        "reading server installer output failed."
                    );
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str) -> Library {
        serde_json::from_value(serde_json::json!({ "name": name })).unwrap()
    }

    fn artifact(
        loader: ModLoader,
        names: &[&str],
    ) -> crate::Result<LoaderArtifact> {
        let libraries =
            names.iter().map(|name| library(name)).collect::<Vec<_>>();
        LoaderArtifact::from_libraries(loader, &libraries)
    }

    #[test]
    fn forge_installer_comes_from_the_forge_maven() {
        let artifact = artifact(
            ModLoader::Forge,
            &[
                "net.minecraftforge:forgespi:7.0.1",
                "net.minecraftforge:forge:1.20.1-47.4.29:universal",
            ],
        )
        .unwrap();
        assert_eq!(
            artifact.installer_url(),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.4.29/forge-1.20.1-47.4.29-installer.jar"
        );
        assert_eq!(
            artifact.installer_path(Path::new("/meta/libraries")),
            Path::new(
                "/meta/libraries/net/minecraftforge/forge/1.20.1-47.4.29/forge-1.20.1-47.4.29-installer.jar"
            )
        );
    }

    #[test]
    fn legacy_forge_versions_keep_their_branch_suffix() {
        let artifact = artifact(
            ModLoader::Forge,
            &["net.minecraftforge:forge:1.7.10-10.13.4.1614-1.7.10"],
        )
        .unwrap();
        assert_eq!(
            artifact.installer_url(),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.7.10-10.13.4.1614-1.7.10/forge-1.7.10-10.13.4.1614-1.7.10-installer.jar"
        );
    }

    #[test]
    fn neoforge_installers_come_from_the_neoforged_maven() {
        let modern = artifact(
            ModLoader::NeoForge,
            &[
                "net.neoforged:bus:8.0.5",
                "net.neoforged:neoforge:21.1.268:universal",
            ],
        )
        .unwrap();
        assert_eq!(
            modern.installer_url(),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.268/neoforge-21.1.268-installer.jar"
        );

        let legacy = artifact(
            ModLoader::NeoForge,
            &["net.neoforged:forge:1.20.1-47.1.106:universal@jar"],
        )
        .unwrap();
        assert_eq!(
            legacy.installer_url(),
            "https://maven.neoforged.net/releases/net/neoforged/forge/1.20.1-47.1.106/forge-1.20.1-47.1.106-installer.jar"
        );
    }

    #[test]
    fn only_the_loaders_own_artifacts_are_accepted() {
        assert!(
            artifact(ModLoader::Forge, &["net.neoforged:neoforge:21.1.268"])
                .is_err()
        );
        assert!(
            artifact(
                ModLoader::NeoForge,
                &["net.minecraftforge:forge:1.20.1-47.4.29"]
            )
            .is_err()
        );
        let error = artifact(ModLoader::Forge, &[]).unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_installer_failed");
        for loader in [ModLoader::Vanilla, ModLoader::Fabric, ModLoader::Quilt]
        {
            let error =
                artifact(loader, &["net.minecraftforge:forge:1.20.1-47.4.29"])
                    .unwrap_err();
            assert_eq!(
                crate::error_code(&error),
                "local_server_unsupported_loader"
            );
        }
    }

    #[test]
    fn versions_with_path_or_url_characters_are_rejected() {
        for version in [
            "../../evil",
            "1.20.1/../x",
            ".hidden",
            "1.20.1?x=1",
            "1.20.1#frag",
            "1.20 1",
            "",
        ] {
            assert!(
                artifact(
                    ModLoader::Forge,
                    &[&format!("net.minecraftforge:forge:{version}")]
                )
                .is_err(),
                "{version}"
            );
        }
        artifact(
            ModLoader::Forge,
            &["net.minecraftforge:forge:1.20.1-47.4.29+build_1"],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn server_args_prefer_the_argument_files() {
        let artifact = artifact(
            ModLoader::Forge,
            &["net.minecraftforge:forge:1.20.1-47.4.29"],
        )
        .unwrap();
        let server = tempfile::tempdir().unwrap();
        assert!(artifact.server_args(server.path()).await.unwrap().is_none());

        let args_dir = server
            .path()
            .join("libraries/net/minecraftforge/forge/1.20.1-47.4.29");
        std::fs::create_dir_all(&args_dir).unwrap();
        std::fs::write(args_dir.join(ARGS_FILE), "").unwrap();
        std::fs::write(server.path().join("forge-1.20.1-47.4.29.jar"), "")
            .unwrap();

        let args = artifact.server_args(server.path()).await.unwrap().unwrap();
        assert_eq!(args.user_jvm_args, None);
        assert_eq!(
            args.launch,
            [format!(
                "@libraries/net/minecraftforge/forge/1.20.1-47.4.29/{ARGS_FILE}"
            )]
        );

        std::fs::write(server.path().join(USER_JVM_ARGS_FILE), "").unwrap();
        let args = artifact.server_args(server.path()).await.unwrap().unwrap();
        assert_eq!(args.user_jvm_args.as_deref(), Some("@user_jvm_args.txt"));
    }

    #[tokio::test]
    async fn server_args_fall_back_to_legacy_jars() {
        let artifact = artifact(
            ModLoader::Forge,
            &["net.minecraftforge:forge:1.12.2-14.23.5.2864"],
        )
        .unwrap();
        let server = tempfile::tempdir().unwrap();
        std::fs::write(
            server
                .path()
                .join("forge-1.12.2-14.23.5.2864-universal.jar"),
            "",
        )
        .unwrap();
        let args = artifact.server_args(server.path()).await.unwrap().unwrap();
        assert_eq!(args.user_jvm_args, None);
        assert_eq!(
            args.launch,
            ["-jar", "forge-1.12.2-14.23.5.2864-universal.jar"]
        );

        std::fs::write(server.path().join("forge-1.12.2-14.23.5.2864.jar"), "")
            .unwrap();
        let args = artifact.server_args(server.path()).await.unwrap().unwrap();
        assert_eq!(args.launch, ["-jar", "forge-1.12.2-14.23.5.2864.jar"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn server_args_ignore_linked_files() {
        let artifact = artifact(
            ModLoader::Forge,
            &["net.minecraftforge:forge:1.12.2-14.23.5.2864"],
        )
        .unwrap();
        let server = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            server.path().join("forge-1.12.2-14.23.5.2864.jar"),
        )
        .unwrap();
        assert!(artifact.server_args(server.path()).await.unwrap().is_none());
    }

    #[cfg(unix)]
    fn fake_java(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-java");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn successful_installer_only_logs_to_its_file() {
        let tools = tempfile::tempdir().unwrap();
        let server = tempfile::tempdir().unwrap();
        let java = fake_java(
            tools.path(),
            "echo \"args: $*\"\necho 'to stderr' >&2\nexit 0",
        );
        let instance_id = "test-installer-success";
        crate::state::clear_log_buffer(instance_id);

        run_installer(
            ModLoader::Forge,
            &java,
            Path::new("installer.jar"),
            server.path(),
            instance_id,
            std::future::pending(),
        )
        .await
        .unwrap();

        let log = std::fs::read_to_string(
            server.path().join("logs/server-installer.log"),
        )
        .unwrap();
        assert!(log.contains(&format!(
            "args: -jar installer.jar --installServer {}",
            server.path().display()
        )));
        assert!(log.contains("to stderr"));
        assert_eq!(
            crate::state::get_log_buffer(instance_id),
            ["installing forge server...", "forge server installed."]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_installer_shows_its_last_lines_on_the_console() {
        let tools = tempfile::tempdir().unwrap();
        let server = tempfile::tempdir().unwrap();
        let java = fake_java(
            tools.path(),
            "i=1\nwhile [ $i -le 60 ]; do echo \"line $i\"; i=$((i+1)); done\nexit 3",
        );
        let instance_id = "test-installer-failure";
        crate::state::clear_log_buffer(instance_id);

        let error = run_installer(
            ModLoader::NeoForge,
            &java,
            Path::new("installer.jar"),
            server.path(),
            instance_id,
            std::future::pending(),
        )
        .await
        .unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_installer_failed");

        let log = std::fs::read_to_string(
            server.path().join("logs/server-installer.log"),
        )
        .unwrap();
        assert_eq!(log.lines().count(), 60);

        let console = crate::state::get_log_buffer(instance_id);
        assert_eq!(console[0], "installing neoforge server...");
        assert!(
            console[1].starts_with("neoforge server install failed:"),
            "{}",
            console[1]
        );
        let tail = (11..=60).map(|i| format!("line {i}")).collect::<Vec<_>>();
        assert_eq!(console[2..], tail);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn canceling_kills_a_running_installer() {
        let tools = tempfile::tempdir().unwrap();
        let server = tempfile::tempdir().unwrap();
        let java = fake_java(tools.path(), "echo started\nexec sleep 60");
        let instance_id = "test-installer-canceled";
        crate::state::clear_log_buffer(instance_id);

        let started = std::time::Instant::now();
        let error = run_installer(
            ModLoader::Forge,
            &java,
            Path::new("installer.jar"),
            server.path(),
            instance_id,
            tokio::time::sleep(Duration::from_millis(300)),
        )
        .await
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(
            error.to_string(),
            crate::install::control::canceled_error().to_string()
        );

        let log = std::fs::read_to_string(
            server.path().join("logs/server-installer.log"),
        )
        .unwrap();
        assert_eq!(log, "started\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn missing_java_is_an_installer_failure() {
        let server = tempfile::tempdir().unwrap();
        let error = run_installer(
            ModLoader::Forge,
            &server.path().join("no-such-java"),
            Path::new("installer.jar"),
            server.path(),
            "test-installer-missing-java",
            std::future::pending(),
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::LocalServerInstallerFailed {
                loader: ModLoader::Forge,
                ..
            })
        ));
    }
}
