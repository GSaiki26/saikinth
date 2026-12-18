use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::watch;
use uuid::Uuid;

static CONTROLS: LazyLock<Mutex<HashMap<Uuid, Arc<InstallControl>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

tokio::task_local! {
    pub(crate) static CURRENT_INSTALL: Arc<InstallControl>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Running,
    Paused,
    Canceling,
    Finishing,
}

#[derive(Debug)]
pub(crate) struct InstallControl {
    mode: watch::Sender<Mode>,
}

impl InstallControl {
    pub(super) fn set_paused(&self, paused: bool) -> crate::Result<()> {
        let mut accepted = false;
        self.mode.send_modify(|mode| {
            if matches!(mode, Mode::Running | Mode::Paused) {
                *mode = if paused { Mode::Paused } else { Mode::Running };
                accepted = true;
            }
        });
        if accepted { Ok(()) } else { Err(unavailable()) }
    }

    pub(super) fn cancel(&self) -> crate::Result<()> {
        let mut accepted = false;
        self.mode.send_modify(|mode| {
            if *mode != Mode::Finishing {
                *mode = Mode::Canceling;
                accepted = true;
            }
        });
        if accepted { Ok(()) } else { Err(unavailable()) }
    }

    pub(super) fn is_canceling(&self) -> bool {
        *self.mode.borrow() == Mode::Canceling
    }

    pub(crate) async fn checkpoint(&self) -> crate::Result<()> {
        let mut mode = self.mode.subscribe();
        loop {
            let current = *mode.borrow_and_update();
            match current {
                Mode::Running => return Ok(()),
                Mode::Canceling => return Err(canceled()),
                Mode::Finishing => return Err(unavailable()),
                Mode::Paused => {}
            }
            mode.changed().await.map_err(|_| unavailable())?;
        }
    }

    pub(super) async fn canceled(&self) {
        let mut mode = self.mode.subscribe();
        loop {
            if *mode.borrow_and_update() == Mode::Canceling {
                return;
            }
            if mode.changed().await.is_err() {
                return;
            }
        }
    }

    pub(super) async fn finish_work(&self) -> crate::Result<()> {
        loop {
            self.checkpoint().await?;
            if self.mode.send_if_modified(|mode| {
                if *mode != Mode::Running {
                    return false;
                }
                *mode = Mode::Finishing;
                true
            }) {
                return Ok(());
            }
        }
    }

    pub(super) fn finish_failed(&self) {
        self.mode.send_modify(|mode| {
            if *mode != Mode::Canceling {
                *mode = Mode::Finishing;
            }
        });
    }
}

pub(super) struct Registration {
    job_id: Uuid,
    pub control: Arc<InstallControl>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut controls =
            CONTROLS.lock().unwrap_or_else(|error| error.into_inner());
        if controls
            .get(&self.job_id)
            .is_some_and(|current| Arc::ptr_eq(current, &self.control))
        {
            controls.remove(&self.job_id);
        }
    }
}

pub(super) fn register(job_id: Uuid) -> Registration {
    let (mode, _) = watch::channel(Mode::Running);
    let control = Arc::new(InstallControl { mode });
    CONTROLS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(job_id, control.clone());
    Registration { job_id, control }
}

pub(super) fn get(job_id: Uuid) -> Option<Arc<InstallControl>> {
    CONTROLS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&job_id)
        .cloned()
}

pub(super) fn snapshot(job_id: Uuid) -> (bool, bool, bool) {
    let Some(control) = get(job_id) else {
        return (false, false, false);
    };
    let mode = *control.mode.borrow();
    (
        mode == Mode::Paused,
        mode == Mode::Canceling,
        matches!(mode, Mode::Running | Mode::Paused),
    )
}

pub(super) async fn checkpoint(job_id: Uuid) -> crate::Result<()> {
    if let Some(control) = get(job_id) {
        control.checkpoint().await?;
    }
    Ok(())
}

/// Resolves once the install job running the current task is canceled.
/// Never resolves outside an install job.
pub(crate) async fn current_job_canceled() {
    if let Ok(control) = CURRENT_INSTALL.try_with(Clone::clone) {
        control.canceled().await;
        if control.is_canceling() {
            return;
        }
    }
    std::future::pending::<()>().await;
}

/// The error a canceled install job ends with.
pub(crate) fn canceled_error() -> crate::Error {
    canceled()
}

fn unavailable() -> crate::Error {
    crate::ErrorKind::InputError(
        "install job is no longer controllable".to_string(),
    )
    .into()
}

fn canceled() -> crate::Error {
    crate::ErrorKind::InputError("install was canceled".to_string()).into()
}

/// Boxes the download before polling so cancellation does not inherit its size.
pub(crate) fn download_step<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = crate::Result<F::Output>> {
    let future = Box::pin(future);
    async move {
        let Ok(control) = CURRENT_INSTALL.try_with(Clone::clone) else {
            return Ok(future.await);
        };
        control.checkpoint().await?;
        tokio::select! {
            biased;
            () = control.canceled() => Err(canceled()),
            output = future => {
                control.checkpoint().await?;
                Ok(output)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// How long a future that must stay pending is polled.
    const PENDING_FOR: Duration = Duration::from_millis(100);
    /// How long a future that must resolve may take.
    const RESOLVES_WITHIN: Duration = Duration::from_secs(5);

    fn is_canceled_error(error: &crate::Error) -> bool {
        matches!(
            error.downcast_ref::<crate::ErrorKind>(),
            Some(crate::ErrorKind::InputError(message))
                if message == "install was canceled"
        )
    }

    fn is_unavailable_error(error: &crate::Error) -> bool {
        matches!(
            error.downcast_ref::<crate::ErrorKind>(),
            Some(crate::ErrorKind::InputError(message))
                if message == "install job is no longer controllable"
        )
    }

    #[test]
    fn canceled_error_is_an_input_error_naming_the_cancel() {
        let error = canceled_error();
        assert!(is_canceled_error(&error), "{error:?}");
    }

    #[tokio::test]
    async fn current_job_canceled_resolves_once_the_job_is_canceled() {
        let registration = register(Uuid::new_v4());
        let control = registration.control.clone();
        CURRENT_INSTALL
            .scope(control.clone(), async move {
                let mut canceled = std::pin::pin!(current_job_canceled());
                assert!(
                    tokio::time::timeout(PENDING_FOR, canceled.as_mut())
                        .await
                        .is_err()
                );
                control.cancel().unwrap();
                tokio::time::timeout(RESOLVES_WITHIN, canceled)
                    .await
                    .unwrap();
            })
            .await;
    }

    #[tokio::test]
    async fn current_job_canceled_resolves_when_already_canceled() {
        let registration = register(Uuid::new_v4());
        registration.control.cancel().unwrap();
        CURRENT_INSTALL
            .scope(registration.control.clone(), async {
                tokio::time::timeout(RESOLVES_WITHIN, current_job_canceled())
                    .await
                    .unwrap();
            })
            .await;
    }

    #[tokio::test]
    async fn current_job_canceled_never_resolves_outside_a_job() {
        assert!(
            tokio::time::timeout(PENDING_FOR, current_job_canceled())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn pausing_and_finishing_are_not_cancellation() {
        let registration = register(Uuid::new_v4());
        let control = registration.control.clone();
        CURRENT_INSTALL
            .scope(control.clone(), async move {
                let mut canceled = std::pin::pin!(current_job_canceled());
                control.set_paused(true).unwrap();
                assert!(
                    tokio::time::timeout(PENDING_FOR, canceled.as_mut())
                        .await
                        .is_err()
                );
                control.set_paused(false).unwrap();
                control.finish_work().await.unwrap();
                assert!(
                    tokio::time::timeout(PENDING_FOR, canceled.as_mut())
                        .await
                        .is_err()
                );
                assert!(is_unavailable_error(&control.cancel().unwrap_err()));
            })
            .await;
    }

    #[tokio::test]
    async fn checkpoint_waits_while_paused_and_fails_once_canceled() {
        let registration = register(Uuid::new_v4());
        let control = registration.control.clone();
        control.checkpoint().await.unwrap();

        control.set_paused(true).unwrap();
        let mut paused = std::pin::pin!(control.checkpoint());
        assert!(
            tokio::time::timeout(PENDING_FOR, paused.as_mut())
                .await
                .is_err()
        );
        control.set_paused(false).unwrap();
        tokio::time::timeout(RESOLVES_WITHIN, paused)
            .await
            .unwrap()
            .unwrap();

        control.set_paused(true).unwrap();
        let mut paused = std::pin::pin!(control.checkpoint());
        assert!(
            tokio::time::timeout(PENDING_FOR, paused.as_mut())
                .await
                .is_err()
        );
        control.cancel().unwrap();
        let error = tokio::time::timeout(RESOLVES_WITHIN, paused)
            .await
            .unwrap()
            .unwrap_err();
        assert!(is_canceled_error(&error), "{error:?}");
        assert!(is_unavailable_error(
            &control.set_paused(false).unwrap_err()
        ));
    }

    #[tokio::test]
    async fn checkpoint_of_an_unknown_job_passes() {
        checkpoint(Uuid::new_v4()).await.unwrap();
    }

    #[test]
    fn failing_a_canceled_job_keeps_it_canceled() {
        let registration = register(Uuid::new_v4());
        registration.control.cancel().unwrap();
        registration.control.finish_failed();
        assert!(registration.control.is_canceling());

        let registration = register(Uuid::new_v4());
        registration.control.finish_failed();
        assert!(!registration.control.is_canceling());
        assert!(is_unavailable_error(
            &registration.control.set_paused(true).unwrap_err()
        ));
    }

    #[test]
    fn snapshot_follows_the_mode_until_the_registration_is_dropped() {
        let job_id = Uuid::new_v4();
        assert_eq!(snapshot(job_id), (false, false, false));

        let registration = register(job_id);
        assert_eq!(snapshot(job_id), (false, false, true));
        registration.control.set_paused(true).unwrap();
        assert_eq!(snapshot(job_id), (true, false, true));
        registration.control.cancel().unwrap();
        assert_eq!(snapshot(job_id), (false, true, false));

        drop(registration);
        assert!(get(job_id).is_none());
        assert_eq!(snapshot(job_id), (false, false, false));
    }

    #[test]
    fn dropping_a_replaced_registration_keeps_the_new_one() {
        let job_id = Uuid::new_v4();
        let old = register(job_id);
        let new = register(job_id);
        drop(old);
        let current = get(job_id).unwrap();
        assert!(Arc::ptr_eq(&current, &new.control));
        drop(new);
        assert!(get(job_id).is_none());
    }

    #[tokio::test]
    async fn download_step_runs_the_download_outside_a_job() {
        assert_eq!(download_step(async { 7 }).await.unwrap(), 7);
    }

    #[tokio::test]
    async fn download_step_skips_the_download_of_a_canceled_job() {
        let registration = register(Uuid::new_v4());
        registration.control.cancel().unwrap();
        let polled = AtomicBool::new(false);
        let error = CURRENT_INSTALL
            .scope(
                registration.control.clone(),
                download_step(async {
                    polled.store(true, Ordering::Release);
                }),
            )
            .await
            .unwrap_err();
        assert!(is_canceled_error(&error), "{error:?}");
        assert!(!polled.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn canceling_interrupts_a_running_download_step() {
        let registration = register(Uuid::new_v4());
        let control = registration.control.clone();
        let canceler = tokio::spawn({
            let control = control.clone();
            async move {
                tokio::time::sleep(PENDING_FOR).await;
                control.cancel().unwrap();
            }
        });
        let error = tokio::time::timeout(
            RESOLVES_WITHIN,
            CURRENT_INSTALL
                .scope(control, download_step(std::future::pending::<()>())),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(is_canceled_error(&error), "{error:?}");
        canceler.await.unwrap();
    }
}
