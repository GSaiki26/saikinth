//! Supervision of dedicated Minecraft server processes run by local server
//! instances
use crate::ErrorKind;
use crate::State;
use crate::launcher::server::LocalServerLaunch;
use crate::state::process::{
    LAUNCHER_LOG_PATH, clear_log_buffer, emit_console_line,
};
use crate::util::io::{IOError, OpenMode, open_no_follow};
use anyhow::{Context, bail};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, MutexGuard, watch};
use tokio::task::JoinHandle;

/// How long a server gets to shut down after `stop` before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to wait for a killed server to be reaped.
const KILL_TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a stopping server can take to be reaped: the stop timeout, then
/// the kill and draining its output.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(
    STOP_TIMEOUT.as_secs()
        + KILL_TIMEOUT.as_secs()
        + OUTPUT_DRAIN_TIMEOUT.as_secs(),
);
/// How long writing one console line may take before the server counts as
/// not reading its input.
const STDIN_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Printed by vanilla and modded servers once the world is loaded, e.g.
/// `Done (3.456s)! For help, type "help"`.
const READY_MARKERS: [&str; 2] = ["Done (", ")! For help"];
/// How long a server may stay `Starting` without printing its ready line.
/// Afterwards it is shown as `Running`, so a server that never prints the
/// line, or prints it differently, does not stay `Starting` forever. Large
/// modpacks can take many minutes to load, so this is generous.
const READY_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// How long the pre-launch hook may run. Starts of every local server wait
/// for it, since it runs under the start lock.
const PRE_LAUNCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Lifecycle of a local server process.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "export-ts",
    derive(ts_rs::TS, postcard_bindgen::PostcardBindings)
)]
#[serde(rename_all = "snake_case")]
pub enum LocalServerState {
    /// The process was spawned and the world is loading.
    Starting,
    /// The server printed its `Done (…)! For help` line and accepts players.
    Running,
    /// `stop` was sent or the process is being killed.
    Stopping,
    /// The process exited after a stop request or with exit code 0, or was
    /// never started in this session.
    Stopped,
    /// The process exited on its own with a non-zero code or could not be
    /// reaped.
    Crashed,
}

impl LocalServerState {
    /// Whether a process may still be running in this state.
    pub fn is_active(self) -> bool {
        match self {
            Self::Starting | Self::Running | Self::Stopping => true,
            Self::Stopped | Self::Crashed => false,
        }
    }
}

/// Last known state of a local server, sent with every change as the
/// `local_server` app event.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[cfg_attr(
    feature = "export-ts",
    derive(ts_rs::TS, postcard_bindgen::PostcardBindings)
)]
pub struct LocalServerStatus {
    pub instance_id: String,
    pub state: LocalServerState,
    /// Exit code of the last run, when it exited with one.
    pub exit_code: Option<i32>,
}

impl LocalServerStatus {
    fn stopped(instance_id: &str) -> Self {
        Self {
            instance_id: instance_id.to_string(),
            state: LocalServerState::Stopped,
            exit_code: None,
        }
    }
}

struct ServerHandle {
    stdin: Mutex<Option<ChildStdin>>,
    /// Set once a write timed out; the input is closed from then on.
    stdin_closed: AtomicBool,
    stop_requested: AtomicBool,
    kill: watch::Sender<bool>,
    exited: watch::Receiver<bool>,
}

impl ServerHandle {
    /// Writes one line to the server's input, giving up after
    /// [`STDIN_WRITE_TIMEOUT`] when the server does not read it. A timed out
    /// write may have left a partial line, so the input is then closed and
    /// later writes fail the same way.
    async fn write_line(&self, line: &str) -> crate::Result<()> {
        let not_reading = || -> crate::Error {
            ErrorKind::LauncherError(
                "the server is not reading console input".to_string(),
            )
            .into()
        };
        let write = async {
            let mut stdin = self.stdin.lock().await;
            if self.stdin_closed.load(Ordering::Acquire) {
                return Err(not_reading());
            }
            let stdin =
                stdin.as_mut().ok_or(ErrorKind::LocalServerNotRunning)?;
            stdin.write_all(line.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await?;
            Ok(())
        };
        match tokio::time::timeout(STDIN_WRITE_TIMEOUT, write).await {
            Ok(result) => result,
            Err(_) => {
                self.stdin_closed.store(true, Ordering::Release);
                if let Ok(mut stdin) = self.stdin.try_lock() {
                    stdin.take();
                }
                Err(not_reading())
            }
        }
    }

    fn request_kill(&self) {
        self.stop_requested.store(true, Ordering::Release);
        self.kill.send_replace(true);
    }

    /// Waits up to `timeout` for the supervisor to record the exit.
    async fn wait_exited(&self, timeout: Duration) -> bool {
        let mut exited = self.exited.clone();
        tokio::time::timeout(timeout, exited.wait_for(|exited| *exited))
            .await
            .is_ok_and(|result| result.is_ok())
    }
}

#[derive(Default)]
pub(crate) struct LocalServerManager {
    handles: DashMap<String, Arc<ServerHandle>>,
    statuses: DashMap<String, LocalServerStatus>,
    start_lock: Mutex<()>,
    /// Held while files a server reads at start are edited directly, and
    /// while a server process is spawned, so such an edit cannot land after
    /// the server started reading them.
    files_lock: Mutex<()>,
    /// Set once the app exits; no server is spawned afterwards.
    shutting_down: AtomicBool,
}

impl LocalServerManager {
    /// Whether the server has a process that has not been reaped yet.
    pub(crate) fn is_active(&self, instance_id: &str) -> bool {
        self.handles.contains_key(instance_id)
    }

    /// Whether the server has an active process that was asked to stop.
    pub(crate) fn is_stopping(&self, instance_id: &str) -> bool {
        self.is_active(instance_id)
            && self.status(instance_id).state == LocalServerState::Stopping
    }

    /// Locks the files the server reads at start for a direct edit. `None`
    /// when a process is active; its files are changed through its console
    /// then. The server cannot start while the guard is held.
    pub(crate) async fn lock_files_if_stopped(
        &self,
        instance_id: &str,
    ) -> Option<MutexGuard<'_, ()>> {
        let guard = self.files_lock.lock().await;
        (!self.is_active(instance_id)).then_some(guard)
    }

    /// Waits for an exiting server's process to be reaped. Returns whether
    /// no process is active anymore.
    pub(crate) async fn wait_stopped(&self, instance_id: &str) -> bool {
        let handle = self
            .handles
            .get(instance_id)
            .map(|handle| Arc::clone(handle.value()));
        match handle {
            Some(handle) => handle.wait_exited(SHUTDOWN_TIMEOUT).await,
            None => true,
        }
    }

    /// Last known status; `Stopped` for servers not started this session.
    pub(crate) fn status(&self, instance_id: &str) -> LocalServerStatus {
        self.statuses
            .get(instance_id)
            .map(|status| status.value().clone())
            .unwrap_or_else(|| LocalServerStatus::stopped(instance_id))
    }

    /// Last known status of every server started this session.
    pub(crate) fn all_statuses(&self) -> Vec<LocalServerStatus> {
        self.statuses
            .iter()
            .map(|status| status.value().clone())
            .collect()
    }

    fn handle(&self, instance_id: &str) -> crate::Result<Arc<ServerHandle>> {
        self.handles
            .get(instance_id)
            .map(|handle| Arc::clone(handle.value()))
            .ok_or_else(|| ErrorKind::LocalServerNotRunning.into())
    }

    fn set_status(
        &self,
        instance_id: &str,
        state: LocalServerState,
        exit_code: Option<i32>,
    ) -> LocalServerStatus {
        let status = LocalServerStatus {
            instance_id: instance_id.to_string(),
            state,
            exit_code,
        };
        self.statuses
            .insert(instance_id.to_string(), status.clone());
        emit_status(&status);
        status
    }

    /// Moves a live server from `from` to `to`, leaving other states alone.
    /// Returns whether the server moved.
    fn transition(
        &self,
        instance_id: &str,
        from: &[LocalServerState],
        to: LocalServerState,
    ) -> bool {
        let changed =
            self.statuses.get_mut(instance_id).and_then(|mut status| {
                from.contains(&status.state).then(|| {
                    status.state = to;
                    status.clone()
                })
            });
        let Some(status) = changed else {
            return false;
        };
        emit_status(&status);
        true
    }

    /// Runs the `pre_launch` hook, then spawns the server process, wrapped by
    /// the `wrapper` hook when set, streams its output to the console log and
    /// supervises it until exit. Fails with `LocalServerAlreadyRunning` when
    /// a process is active.
    pub(crate) async fn start(
        &self,
        instance_id: &str,
        launch: LocalServerLaunch,
        env: Vec<(String, String)>,
        hooks: ServerHooks,
        state: Arc<State>,
    ) -> crate::Result<LocalServerStatus> {
        let _start_guard = self.start_lock.lock().await;
        if self.is_active(instance_id) {
            bail!(ErrorKind::LocalServerAlreadyRunning);
        }
        if let Some(pre_launch) = &hooks.pre_launch {
            run_pre_launch_hook(pre_launch, &env, &launch.working_dir).await?;
        }

        clear_log_buffer(instance_id);
        let log_file = open_console_log(launch.working_dir.clone()).await;

        let mut command = match hooks.wrapper {
            Some(mut wrapper) if !wrapper.is_empty() => {
                let mut command = Command::new(wrapper.remove(0));
                command.args(wrapper).arg(&launch.java_path);
                command
            }
            _ => Command::new(&launch.java_path),
        };
        command
            .args(&launch.args)
            .envs(env.iter().cloned())
            .current_dir(&launch.working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);

        tracing::info!(
            instance_id,
            java_path = %launch.java_path.display(),
            "Starting local server"
        );
        let files_guard = self.files_lock.lock().await;
        if self.shutting_down.load(Ordering::Acquire) {
            bail!(ErrorKind::LauncherError(
                "the app is shutting down".to_string()
            ));
        }
        let mut child = command
            .spawn()
            .map_err(|error| IOError::with_path(error, &launch.java_path))
            .context(ErrorKind::LauncherError(
                "could not start the server process".to_string(),
            ))?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (kill, kill_rx) = watch::channel(false);
        let (exited_tx, exited) = watch::channel(false);
        let handle = Arc::new(ServerHandle {
            stdin: Mutex::new(stdin),
            stdin_closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            kill,
            exited,
        });
        self.handles
            .insert(instance_id.to_string(), Arc::clone(&handle));
        drop(files_guard);
        let status =
            self.set_status(instance_id, LocalServerState::Starting, None);

        let mut readers = Vec::with_capacity(2);
        if let Some(stdout) = stdout {
            readers.push(spawn_reader(
                instance_id,
                stdout,
                log_file.clone(),
                Arc::clone(&state),
            ));
        }
        if let Some(stderr) = stderr {
            readers.push(spawn_reader(
                instance_id,
                stderr,
                log_file,
                Arc::clone(&state),
            ));
        }

        let instance_id = instance_id.to_string();
        let post_exit = hooks.post_exit;
        let working_dir = launch.working_dir;
        tokio::spawn(async move {
            let supervised = supervise(
                &instance_id,
                child,
                handle,
                kill_rx,
                readers,
                &state,
            );
            tokio::pin!(supervised);
            tokio::select! {
                () = &mut supervised => {}
                () = tokio::time::sleep(READY_TIMEOUT) => {
                    state.local_servers.assume_ready(&instance_id);
                    supervised.await;
                }
            }
            exited_tx.send_replace(true);
            if let Some(hook) = post_exit {
                run_post_exit_hook(&instance_id, &hook, env, &working_dir);
            }
        });

        Ok(status)
    }

    /// Writes one console line to the server's input.
    pub(crate) async fn send_command(
        &self,
        instance_id: &str,
        command: &str,
    ) -> crate::Result<()> {
        self.handle(instance_id)?.write_line(command).await
    }

    /// Asks the server to save and stop, killing it if it does not exit in time.
    pub(crate) async fn stop(
        &self,
        instance_id: &str,
    ) -> crate::Result<LocalServerStatus> {
        let handle = self.handle(instance_id)?;
        handle.stop_requested.store(true, Ordering::Release);
        self.begin_stopping(instance_id);

        let stopped = match handle.write_line("stop").await {
            Ok(()) => handle.wait_exited(STOP_TIMEOUT).await,
            Err(error) => {
                tracing::warn!(
                    instance_id,
                    error_kind = crate::error_code(&error),
                    %error,
                    "Could not send stop to local server"
                );
                false
            }
        };
        if !stopped {
            tracing::warn!(
                instance_id,
                timeout_secs = STOP_TIMEOUT.as_secs(),
                "Local server did not stop in time, killing it"
            );
            self.kill_handle(instance_id, &handle).await?;
        }

        Ok(self.status(instance_id))
    }

    /// Stops every active server concurrently for the app exit, each through
    /// [`Self::stop`], so each is killed after [`STOP_TIMEOUT`] and waited on
    /// for at most [`SHUTDOWN_TIMEOUT`]. No server starts afterwards.
    pub(crate) async fn stop_all(&self) {
        self.shutting_down.store(true, Ordering::Release);
        drop(self.files_lock.lock().await);
        let instance_ids = self
            .handles
            .iter()
            .map(|handle| handle.key().clone())
            .collect::<Vec<_>>();
        if instance_ids.is_empty() {
            return;
        }
        tracing::info!(
            count = instance_ids.len(),
            "stopping local servers for exit..."
        );
        let results = futures::future::join_all(
            instance_ids
                .iter()
                .map(|instance_id| self.stop(instance_id)),
        )
        .await;
        let mut failed = 0_usize;
        for (instance_id, result) in instance_ids.iter().zip(results) {
            match result {
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.downcast_ref::<ErrorKind>(),
                        Some(ErrorKind::LocalServerNotRunning)
                    ) => {}
                Err(error) => {
                    failed += 1;
                    tracing::error!(
                        instance_id,
                        error_kind = crate::error_code(&error),
                        %error,
                        "stopping local server for exit failed."
                    );
                }
            }
        }
        tracing::info!(
            count = instance_ids.len(),
            failed,
            "local servers stopped for exit."
        );
    }

    /// Kills the process without saving and waits for it to be reaped.
    pub(crate) async fn kill(
        &self,
        instance_id: &str,
    ) -> crate::Result<LocalServerStatus> {
        let handle = self.handle(instance_id)?;
        self.begin_stopping(instance_id);
        self.kill_handle(instance_id, &handle).await?;
        Ok(self.status(instance_id))
    }

    /// Moves a server still `Starting` after [`READY_TIMEOUT`] to `Running`.
    /// The process keeps running and stays controllable either way.
    fn assume_ready(&self, instance_id: &str) {
        if self.transition(
            instance_id,
            &[LocalServerState::Starting],
            LocalServerState::Running,
        ) {
            tracing::warn!(
                instance_id,
                error_kind = "launcher_error",
                timeout_secs = READY_TIMEOUT.as_secs(),
                "local server ready line not seen, assuming it is running."
            );
            crate::state::refresh_presence();
        }
    }

    /// Marks a live server as stopping. A running server stops being shown
    /// as hosted in the Discord presence.
    fn begin_stopping(&self, instance_id: &str) {
        if self.transition(
            instance_id,
            &[LocalServerState::Starting, LocalServerState::Running],
            LocalServerState::Stopping,
        ) {
            crate::state::refresh_presence();
        }
    }

    async fn kill_handle(
        &self,
        instance_id: &str,
        handle: &ServerHandle,
    ) -> crate::Result<()> {
        handle.request_kill();
        if handle
            .wait_exited(KILL_TIMEOUT + OUTPUT_DRAIN_TIMEOUT)
            .await
        {
            return Ok(());
        }

        tracing::error!(
            instance_id,
            error_kind = "launcher_error",
            "Local server did not exit after being killed"
        );
        bail!(ErrorKind::LauncherError(
            "the server process did not exit after being killed".to_string()
        ))
    }
}

/// Hook commands of a server start, already expanded.
#[derive(Debug, Default)]
pub(crate) struct ServerHooks {
    /// Command run to completion before the server is spawned. A non-zero
    /// exit, or running longer than [`PRE_LAUNCH_TIMEOUT`], aborts the start.
    pub pre_launch: Option<String>,
    /// Command the Java command is appended to.
    pub wrapper: Option<Vec<String>>,
    /// Command spawned after the server exits, whether it stopped or
    /// crashed. It is not waited on, like the client's post-exit hook.
    pub post_exit: Option<String>,
}

/// Runs the pre-launch hook to completion, like client launches do, but
/// kills it after [`PRE_LAUNCH_TIMEOUT`].
async fn run_pre_launch_hook(
    hook: &str,
    env: &[(String, String)],
    working_dir: &std::path::Path,
) -> crate::Result<()> {
    let mut parts = shlex::split(hook)
        .ok_or(ErrorKind::LauncherError(format!(
            "invalid pre-launch command {hook}",
        )))?
        .into_iter();
    let Some(program) = parts.next() else {
        return Ok(());
    };
    tracing::info!("running local server pre-launch hook...");
    let mut child = Command::new(program)
        .args(parts)
        .envs(env.iter().cloned())
        .current_dir(working_dir)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| IOError::with_path(error, working_dir))?;
    let Ok(result) =
        tokio::time::timeout(PRE_LAUNCH_TIMEOUT, child.wait()).await
    else {
        tracing::warn!(
            error_kind = "launcher_error",
            timeout_secs = PRE_LAUNCH_TIMEOUT.as_secs(),
            "local server pre-launch hook timed out."
        );
        bail!(ErrorKind::LauncherError(format!(
            "pre-launch hook did not finish within {} minutes",
            PRE_LAUNCH_TIMEOUT.as_secs() / 60
        )));
    };
    let result = result.map_err(IOError::from)?;
    if !result.success() {
        bail!(ErrorKind::LauncherError(format!(
            "non-zero exit code for pre-launch hook ({})",
            result.code().unwrap_or(-1)
        )));
    }
    tracing::info!("local server pre-launch hook finished.");
    Ok(())
}

fn run_post_exit_hook(
    instance_id: &str,
    hook: &str,
    env: Vec<(String, String)>,
    working_dir: &std::path::Path,
) {
    let Some(mut parts) = shlex::split(hook).map(Vec::into_iter) else {
        tracing::warn!(
            instance_id,
            error_kind = "launcher_error",
            "local server post-exit command is invalid."
        );
        return;
    };
    let Some(program) = parts.next() else {
        return;
    };
    tracing::info!(instance_id, "running local server post-exit hook...");
    if let Err(error) = Command::new(program)
        .args(parts)
        .envs(env)
        .current_dir(working_dir)
        .spawn()
    {
        tracing::warn!(
            instance_id,
            error_kind = "filesystem_error",
            %error,
            "running local server post-exit hook failed."
        );
    }
}

fn emit_status(status: &LocalServerStatus) {
    if let Err(error) = crate::event::emit::emit_local_server(status) {
        tracing::warn!(
            instance_id = %status.instance_id,
            error_kind = crate::error_code(&error),
            %error,
            "Failed to emit local server status"
        );
    }
}

/// Opens `logs/launcher_log.txt` for the console output of this run, so the
/// logs page can show it like client output.
async fn open_console_log(
    instance_dir: PathBuf,
) -> Option<Arc<Mutex<tokio::fs::File>>> {
    let header = format!(
        "# Local server console log started at {}\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    );
    let opened = tokio::task::spawn_blocking(move || {
        let relative = PathBuf::from_iter(LAUNCHER_LOG_PATH);
        let mut file =
            open_no_follow(&instance_dir, &relative, OpenMode::Truncate)?;
        std::io::Write::write_all(&mut file, header.as_bytes())?;
        Ok::<_, std::io::Error>(file)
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
                "Unable to open local server console log"
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                error_kind = "internal_error",
                %error,
                "Unable to open local server console log"
            );
            None
        }
    }
}

fn spawn_reader<R>(
    instance_id: &str,
    reader: R,
    log_file: Option<Arc<Mutex<tokio::fs::File>>>,
    state: Arc<State>,
) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let instance_id = instance_id.to_string();
    tokio::spawn(async move {
        read_output(&instance_id, reader, log_file, &state).await;
    })
}

/// Streams console output line by line. Output that is not valid UTF-8 is
/// decoded lossily so the pipe keeps being drained.
async fn read_output<R>(
    instance_id: &str,
    reader: R,
    log_file: Option<Arc<Mutex<tokio::fs::File>>>,
    state: &State,
) where
    R: AsyncRead + Unpin,
{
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
                            instance_id,
                            error_kind = "filesystem_error",
                            %error,
                            "Failed to write local server console log"
                        );
                    }
                }

                emit_console_line(instance_id, line);

                if READY_MARKERS.iter().all(|marker| line.contains(marker))
                    && state.local_servers.transition(
                        instance_id,
                        &[LocalServerState::Starting],
                        LocalServerState::Running,
                    )
                {
                    crate::state::refresh_presence();
                }
            }
            Err(error) => {
                tracing::warn!(
                    instance_id,
                    error_kind = "filesystem_error",
                    %error,
                    "Stopped reading local server output"
                );
                break;
            }
        }
    }
}

/// Owns the child until it exits, then records the final status. Every
/// failure path still ends with the server marked as no longer running.
async fn supervise(
    instance_id: &str,
    mut child: Child,
    handle: Arc<ServerHandle>,
    mut kill_rx: watch::Receiver<bool>,
    mut readers: Vec<JoinHandle<()>>,
    state: &State,
) {
    let killed = async {
        if kill_rx.wait_for(|kill| *kill).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    let exit = tokio::select! {
        result = child.wait() => result.map(Some),
        () = killed => {
            if let Err(error) = child.start_kill() {
                tracing::warn!(
                    instance_id,
                    error_kind = "launcher_error",
                    %error,
                    "Failed to kill local server"
                );
            }
            match tokio::time::timeout(KILL_TIMEOUT, child.wait()).await {
                Ok(result) => result.map(Some),
                Err(_) => Ok(None),
            }
        }
    };

    if tokio::time::timeout(
        OUTPUT_DRAIN_TIMEOUT,
        futures::future::join_all(readers.iter_mut()),
    )
    .await
    .is_err()
    {
        for reader in &readers {
            reader.abort();
        }
    }

    let stop_requested = handle.stop_requested.load(Ordering::Acquire);
    let (final_state, exit_code) = match exit {
        Ok(Some(status)) => {
            let code = status.code();
            let final_state = if stop_requested || code == Some(0) {
                LocalServerState::Stopped
            } else {
                LocalServerState::Crashed
            };
            (final_state, code)
        }
        Ok(None) => {
            tracing::error!(
                instance_id,
                error_kind = "launcher_error",
                "Local server was not reaped after being killed"
            );
            (LocalServerState::Crashed, None)
        }
        Err(error) => {
            tracing::error!(
                instance_id,
                error_kind = "launcher_error",
                %error,
                "Failed to wait for local server"
            );
            (LocalServerState::Crashed, None)
        }
    };

    handle.stdin.lock().await.take();
    state
        .local_servers
        .set_status(instance_id, final_state, exit_code);
    state.local_servers.handles.remove(instance_id);
    crate::state::refresh_presence();
    tracing::info!(
        instance_id,
        state = ?final_state,
        exit_code,
        "Local server exited"
    );
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn handle_for(child: &mut Child) -> ServerHandle {
        let (kill, _) = watch::channel(false);
        let (_, exited) = watch::channel(false);
        ServerHandle {
            stdin: Mutex::new(child.stdin.take()),
            stdin_closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            kill,
            exited,
        }
    }

    fn spawn(script: &str) -> Child {
        Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    }

    #[tokio::test]
    async fn writes_reach_a_reading_server() {
        let mut child = spawn("read line; echo \"got $line\"");
        let handle = handle_for(&mut child);
        handle.write_line("stop").await.unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "got stop\n");
    }

    #[tokio::test]
    async fn a_server_not_reading_input_gets_its_input_closed() {
        let mut child = spawn("sleep 30");
        let handle = handle_for(&mut child);
        let line = "x".repeat(4 * 1024 * 1024);

        let started = std::time::Instant::now();
        let error = handle.write_line(&line).await.unwrap_err();
        assert!(started.elapsed() < STDIN_WRITE_TIMEOUT * 2);
        assert!(error.to_string().contains("not reading console input"));
        assert!(handle.stdin_closed.load(Ordering::Acquire));
        assert!(handle.stdin.lock().await.is_none());

        let started = std::time::Instant::now();
        let error = handle.write_line("stop").await.unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(error.to_string().contains("not reading console input"));
    }

    #[tokio::test]
    async fn writing_after_exit_reports_not_running() {
        let (kill, _) = watch::channel(false);
        let (_, exited) = watch::channel(false);
        let handle = ServerHandle {
            stdin: Mutex::new(None),
            stdin_closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            kill,
            exited,
        };
        let error = handle.write_line("list").await.unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_not_running");
    }

    #[test]
    fn unknown_servers_report_stopped() {
        let manager = LocalServerManager::default();
        assert!(!manager.is_active("missing"));
        let status = manager.status("missing");
        assert_eq!(status.instance_id, "missing");
        assert_eq!(status.state, LocalServerState::Stopped);
        assert_eq!(status.exit_code, None);
    }

    fn handle_with_exit(exited: watch::Receiver<bool>) -> ServerHandle {
        let (kill, _) = watch::channel(false);
        ServerHandle {
            stdin: Mutex::new(None),
            stdin_closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            kill,
            exited,
        }
    }

    #[test]
    fn only_live_states_are_active() {
        for (state, active, wire) in [
            (LocalServerState::Starting, true, "starting"),
            (LocalServerState::Running, true, "running"),
            (LocalServerState::Stopping, true, "stopping"),
            (LocalServerState::Stopped, false, "stopped"),
            (LocalServerState::Crashed, false, "crashed"),
        ] {
            assert_eq!(state.is_active(), active, "{state:?}");
            assert_eq!(serde_json::to_value(state).unwrap(), wire);
            assert_eq!(
                serde_json::from_value::<LocalServerState>(wire.into())
                    .unwrap(),
                state
            );
        }
    }

    #[test]
    fn transitions_only_move_servers_in_the_listed_states() {
        let manager = LocalServerManager::default();
        manager.set_status("server", LocalServerState::Starting, None);

        manager.transition(
            "server",
            &[LocalServerState::Starting],
            LocalServerState::Running,
        );
        assert_eq!(manager.status("server").state, LocalServerState::Running);

        manager.transition(
            "server",
            &[LocalServerState::Starting],
            LocalServerState::Stopping,
        );
        assert_eq!(manager.status("server").state, LocalServerState::Running);

        manager.transition(
            "unknown",
            &[LocalServerState::Stopped],
            LocalServerState::Running,
        );
        assert_eq!(manager.status("unknown").state, LocalServerState::Stopped);

        let statuses = manager.all_statuses();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].instance_id, "server");
    }

    #[test]
    fn final_status_keeps_the_exit_code() {
        let manager = LocalServerManager::default();
        manager.set_status("server", LocalServerState::Running, None);
        let status =
            manager.set_status("server", LocalServerState::Crashed, Some(1));
        assert_eq!(status.state, LocalServerState::Crashed);
        assert_eq!(status.exit_code, Some(1));
        let recorded = manager.status("server");
        assert_eq!(recorded.state, LocalServerState::Crashed);
        assert_eq!(recorded.exit_code, Some(1));
        assert!(!manager.is_active("server"));
    }

    #[tokio::test]
    async fn controlling_a_server_that_is_not_running_fails() {
        let manager = LocalServerManager::default();
        let error = manager.send_command("missing", "list").await.unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_not_running");
        let error = manager.stop("missing").await.unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_not_running");
        let error = manager.kill("missing").await.unwrap_err();
        assert_eq!(crate::error_code(&error), "local_server_not_running");
        assert!(manager.all_statuses().is_empty());
    }

    #[tokio::test]
    async fn waiting_for_exit_reports_whether_the_supervisor_recorded_it() {
        let (exited_tx, exited) = watch::channel(false);
        let handle = handle_with_exit(exited);
        assert!(!handle.wait_exited(Duration::from_millis(50)).await);
        exited_tx.send_replace(true);
        assert!(handle.wait_exited(Duration::from_secs(1)).await);

        let (exited_tx, exited) = watch::channel(false);
        let handle = handle_with_exit(exited);
        drop(exited_tx);
        assert!(!handle.wait_exited(Duration::from_secs(1)).await);
    }

    #[test]
    fn requesting_a_kill_marks_the_stop_as_requested() {
        let (kill, kill_rx) = watch::channel(false);
        let (_, exited) = watch::channel(false);
        let handle = ServerHandle {
            stdin: Mutex::new(None),
            stdin_closed: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            kill,
            exited,
        };
        handle.request_kill();
        assert!(handle.stop_requested.load(Ordering::Acquire));
        assert!(*kill_rx.borrow());
    }

    #[tokio::test]
    async fn post_exit_hook_runs_in_the_server_folder_with_its_env() {
        let server = tempfile::tempdir().unwrap();
        run_post_exit_hook(
            "test-post-exit-hook",
            "sh -c 'echo \"$SAIKINTH_TEST_HOOK\" > hook-ran.txt'",
            vec![("SAIKINTH_TEST_HOOK".to_string(), "done".to_string())],
            server.path(),
        );

        let marker = server.path().join("hook-ran.txt");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(contents) = std::fs::read_to_string(&marker)
                && contents == "done\n"
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "post-exit hook did not run"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[test]
    fn invalid_or_empty_post_exit_hooks_are_skipped() {
        let server = tempfile::tempdir().unwrap();
        for hook in ["sh -c 'unterminated", "", "   "] {
            run_post_exit_hook(
                "test-post-exit-hook-invalid",
                hook,
                Vec::new(),
                server.path(),
            );
        }
        assert_eq!(std::fs::read_dir(server.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn console_log_starts_fresh_with_a_header() {
        let server = tempfile::tempdir().unwrap();
        let log_path = server.path().join("logs/launcher_log.txt");
        std::fs::create_dir_all(log_path.parent().unwrap()).unwrap();
        std::fs::write(&log_path, "previous run\n").unwrap();

        let log = open_console_log(server.path().to_path_buf()).await.unwrap();
        log.lock().await.write_all(b"line\n").await.unwrap();
        log.lock().await.flush().await.unwrap();
        drop(log);

        let contents = std::fs::read_to_string(&log_path).unwrap();
        assert!(
            contents.starts_with("# Local server console log started at "),
            "{contents:?}"
        );
        assert!(contents.ends_with("\n\nline\n"), "{contents:?}");
        assert!(!contents.contains("previous run"));
    }

    #[tokio::test]
    async fn console_log_does_not_follow_links() {
        let server = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(outside.path(), "outside\n").unwrap();
        std::fs::create_dir_all(server.path().join("logs")).unwrap();
        std::os::unix::fs::symlink(
            outside.path(),
            server.path().join("logs/launcher_log.txt"),
        )
        .unwrap();

        assert!(
            open_console_log(server.path().to_path_buf())
                .await
                .is_none()
        );
        assert_eq!(
            std::fs::read_to_string(outside.path()).unwrap(),
            "outside\n"
        );
    }
}
