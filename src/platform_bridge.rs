use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedSender;

use crate::actions::{Action, DeviceOp, DeviceOpKind, OpStatus};
use crate::commands::PlatformCommand;
use crate::platform::path_completions::list_path_completions;
use crate::platform::{MemSnapshot, PlatformError, PlatformProvider};

/// The bridge thread is gone (it panicked or already handled `Shutdown`), so commands go nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeClosed;

impl std::fmt::Display for BridgeClosed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("platform thread stopped unexpectedly")
    }
}

impl std::error::Error for BridgeClosed {}

pub struct PlatformBridge {
    cmd_tx: std::sync::mpsc::Sender<PlatformCommand>,
    thread: std::thread::JoinHandle<()>,
}

impl PlatformBridge {
    pub fn spawn_with_backend(
        mut backend: Box<dyn PlatformProvider>,
        action_tx: UnboundedSender<Action>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            while let Ok(command) = cmd_rx.recv() {
                match command {
                    PlatformCommand::Collect { include_processes } => {
                        let _ = action_tx.send(Action::CollectStarted);
                        Self::handle_collect(&mut *backend, &action_tx, include_processes);
                        let _ = action_tx.send(Action::CollectFinished);
                    }
                    PlatformCommand::DeviceOp {
                        path,
                        kind,
                        priority,
                    } => {
                        Self::handle_device_op(&mut *backend, &action_tx, path, kind, priority);
                    }
                    PlatformCommand::CreateSwap(request) => {
                        let job = backend.prepare_create_swap(request);
                        let progress_action_tx = action_tx.clone();
                        std::thread::spawn(move || {
                            job(&mut |progress| {
                                let _ =
                                    progress_action_tx.send(Action::CreateSwapProgress(progress));
                            });
                        });
                    }
                    PlatformCommand::KillProcess { pid } => {
                        let result = backend.kill_process(pid);
                        let action = match result {
                            Ok(()) => Action::KillProcessResult {
                                pid,
                                success: true,
                                msg: None,
                            },
                            Err(error) => Action::KillProcessResult {
                                pid,
                                success: false,
                                msg: Some(error.to_string()),
                            },
                        };
                        let _ = action_tx.send(action);
                    }
                    PlatformCommand::ListPathCompletions { partial } => {
                        // Runs on the bridge thread: a slow network mount delays the next
                        // collect but never the input loop.
                        let completions = list_path_completions(&partial);
                        if !completions.is_empty() {
                            let _ = action_tx.send(Action::CreateSwapSetCompletions(completions));
                        }
                    }
                    PlatformCommand::Shutdown => break,
                }
            }
        });
        Self { cmd_tx, thread }
    }

    /// A collection in flight would hide a dead thread (its `CollectFinished` never comes, so
    /// nothing is sent again), hence the periodic liveness check instead of relying on `send`.
    pub fn ensure_running(&self) -> Result<(), BridgeClosed> {
        if self.thread.is_finished() {
            Err(BridgeClosed)
        } else {
            Ok(())
        }
    }

    pub fn send(&self, command: PlatformCommand) -> Result<(), BridgeClosed> {
        self.cmd_tx.send(command).map_err(|_| BridgeClosed)
    }

    fn handle_collect(
        backend: &mut dyn PlatformProvider,
        action_tx: &UnboundedSender<Action>,
        include_processes: bool,
    ) {
        let result: crate::platform::Result<MemSnapshot> = (|| {
            let ram = backend.system_ram()?;
            let swap = backend.system_swap()?;
            let devices = backend.swap_devices()?;
            let processes = if include_processes {
                backend.process_list()?
            } else {
                vec![]
            };
            Ok(MemSnapshot {
                timestamp: std::time::Instant::now(),
                ram,
                swap,
                devices,
                processes,
            })
        })();
        match result {
            Ok(snapshot) => {
                let _ = action_tx.send(Action::UpdateSnapshot(snapshot));
            }
            Err(error) => {
                let _ = action_tx.send(Action::SetError(error.to_string()));
            }
        }
    }

    fn handle_device_op(
        backend: &mut dyn PlatformProvider,
        action_tx: &UnboundedSender<Action>,
        path: PathBuf,
        kind: DeviceOpKind,
        priority: Option<i16>,
    ) {
        let result: Result<(), DeviceOpError> = match kind {
            DeviceOpKind::On => backend.swap_on(&path, priority).map_err(Into::into),
            DeviceOpKind::Off => backend.swap_off(&path).map_err(Into::into),
            DeviceOpKind::OffAndDelete => ensure_regular_file(&path)
                .and_then(|()| backend.swap_off(&path))
                .map_err(DeviceOpError::from)
                .and_then(|()| {
                    delete_regular_file(&path).map_err(DeviceOpError::DeleteAfterDeactivate)
                }),
            DeviceOpKind::DeleteOnly => delete_regular_file(&path).map_err(DeviceOpError::Delete),
            DeviceOpKind::Reset => backend.swap_reset(&path, priority).map_err(Into::into),
        };
        backend.invalidate_device_cache();
        let status = match result {
            Ok(_) => OpStatus::Done,
            Err(error) => OpStatus::Error(error.to_string()),
        };
        let _ = action_tx.send(Action::DeviceOpUpdate(DeviceOp { path, kind, status }));
    }
}

/// Which part of a device operation failed; its text becomes `OpStatus::Error`.
#[derive(Debug, thiserror::Error)]
enum DeviceOpError {
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error("delete failed: {0}")]
    Delete(#[source] PlatformError),
    #[error("deactivated; delete failed: {0}")]
    DeleteAfterDeactivate(#[source] PlatformError),
}

/// The delete runs as root on a path chosen from a list that refreshes every second, so
/// anything that is not a plain file (directory, device, symlink) is refused.
fn ensure_regular_file(path: &Path) -> Result<(), PlatformError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|source| PlatformError::Inspect {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.is_file() {
        Ok(())
    } else {
        Err(PlatformError::NotRegularFile {
            path: path.to_path_buf(),
        })
    }
}

fn delete_regular_file(path: &Path) -> Result<(), PlatformError> {
    ensure_regular_file(path)?;
    std::fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{
        Capabilities, CreateSwapJob, CreateSwapPlan, CreateSwapProgress, CreateSwapRequest,
        PlatformProvider, ProcessRow, StepId, StepStatus, SwapDevice, SwapInfo, SwapPriority,
    };
    use crate::test_support::TempDir;
    use rstest::rstest;
    use std::io;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct MockBackend {
        ram: SwapInfo,
        swap: SwapInfo,
        devices: Vec<SwapDevice>,
        processes: Vec<ProcessRow>,
        fail: bool,
        fail_swap_off: bool,
        swap_off_calls: Arc<AtomicUsize>,
        swap_on_calls: Arc<Mutex<Vec<SwapOnCall>>>,
        cache_invalidations: Arc<AtomicUsize>,
        create_swap_gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        create_swap_requests: Arc<Mutex<Vec<CreateSwapRequest>>>,
    }

    type SwapOnCall = (PathBuf, Option<i16>);

    impl MockBackend {
        fn healthy() -> Self {
            Self {
                ram: SwapInfo::new(16_000_000, 8_000_000),
                swap: SwapInfo::new(4_000_000, 1_000_000),
                devices: vec![],
                processes: vec![ProcessRow {
                    pid: 1,
                    name: "init".into(),
                    exe_path: None,
                    user: "root".into(),
                    rss: 1024,
                    swap: 512,
                    cpu_pct: 0.5,
                    threads: 1,
                    status: 'S',
                }],
                fail: false,
                fail_swap_off: false,
                swap_off_calls: Arc::new(AtomicUsize::new(0)),
                swap_on_calls: Arc::default(),
                cache_invalidations: Arc::new(AtomicUsize::new(0)),
                create_swap_gate: Mutex::new(None),
                create_swap_requests: Arc::default(),
            }
        }

        /// The create-swap job reports step 0 as running, then waits for `release`
        /// before reporting it done, so a test can observe the bridge mid-creation.
        fn with_create_swap_gate(release: std::sync::mpsc::Receiver<()>) -> Self {
            Self {
                create_swap_gate: Mutex::new(Some(release)),
                ..Self::healthy()
            }
        }

        fn failing_swap_off() -> Self {
            Self {
                fail_swap_off: true,
                ..Self::healthy()
            }
        }

        fn failing() -> Self {
            Self {
                fail: true,
                ..Self::healthy()
            }
        }
    }

    impl PlatformProvider for MockBackend {
        fn system_ram(&mut self) -> crate::platform::Result<SwapInfo> {
            if self.fail {
                return Err(io::Error::other("mock ram error").into());
            }
            Ok(self.ram.clone())
        }
        fn system_swap(&mut self) -> crate::platform::Result<SwapInfo> {
            if self.fail {
                return Err(io::Error::other("mock swap error").into());
            }
            Ok(self.swap.clone())
        }
        fn swap_devices(&mut self) -> crate::platform::Result<Vec<SwapDevice>> {
            if self.fail {
                return Err(io::Error::other("mock devices error").into());
            }
            Ok(self.devices.clone())
        }
        fn process_list(&mut self) -> crate::platform::Result<Vec<ProcessRow>> {
            Ok(self.processes.clone())
        }
        fn swap_on(&self, device: &Path, priority: Option<i16>) -> crate::platform::Result<()> {
            self.swap_on_calls
                .lock()
                .unwrap()
                .push((device.to_path_buf(), priority));
            Ok(())
        }
        fn swap_off(&self, _device: &Path) -> crate::platform::Result<()> {
            self.swap_off_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_swap_off {
                return Err(io::Error::other("mock swapoff error").into());
            }
            Ok(())
        }
        fn kill_process(&self, _pid: u32) -> crate::platform::Result<()> {
            Ok(())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                can_swap_on: true,
                has_per_process: true,
            }
        }
        fn invalidate_device_cache(&self) {
            self.cache_invalidations.fetch_add(1, Ordering::SeqCst);
        }
        fn prepare_create_swap(&self, request: CreateSwapRequest) -> CreateSwapJob {
            self.create_swap_requests.lock().unwrap().push(request);
            let gate = self.create_swap_gate.lock().unwrap().take();
            Box::new(move |report| {
                report(CreateSwapProgress::StepUpdate {
                    step: StepId::DiskSpace,
                    status: StepStatus::Running,
                });
                if let Some(release) = gate {
                    let _ = release.recv();
                }
                report(CreateSwapProgress::StepUpdate {
                    step: StepId::DiskSpace,
                    status: StepStatus::Done,
                });
            })
        }
    }

    fn recv_action(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Action {
        receiver
            .blocking_recv()
            .expect("channel closed before action received")
    }

    #[test]
    fn collect_sends_update_snapshot() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        // CollectStarted arrives first; skip it to reach the payload
        let _started = recv_action(&mut action_rx);
        let action = recv_action(&mut action_rx);
        assert!(matches!(action, Action::UpdateSnapshot(_)));
    }

    #[test]
    fn collect_includes_processes_when_requested() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: true,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        // CollectStarted arrives first; skip it to reach the payload
        let _started = recv_action(&mut action_rx);
        let action = recv_action(&mut action_rx);
        if let Action::UpdateSnapshot(snapshot) = action {
            assert_eq!(snapshot.processes.len(), 1);
        } else {
            panic!("expected UpdateSnapshot");
        }
    }

    #[test]
    fn collect_skips_processes_when_not_requested() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        // CollectStarted arrives first; skip it to reach the payload
        let _started = recv_action(&mut action_rx);
        let action = recv_action(&mut action_rx);
        if let Action::UpdateSnapshot(snapshot) = action {
            assert!(snapshot.processes.is_empty());
        } else {
            panic!("expected UpdateSnapshot");
        }
    }

    #[test]
    fn collect_error_sends_set_error() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::failing()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        // CollectStarted arrives first; skip it to reach the payload
        let _started = recv_action(&mut action_rx);
        let action = recv_action(&mut action_rx);
        assert!(matches!(action, Action::SetError(_)));
    }

    #[test]
    fn device_op_sends_update() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::DeviceOp {
                path: "/dev/sda2".into(),
                kind: DeviceOpKind::On,
                priority: None,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        let action = recv_action(&mut action_rx);
        if let Action::DeviceOpUpdate(device_op) = action {
            assert_eq!(device_op.status, OpStatus::Done);
            assert_eq!(device_op.kind, DeviceOpKind::On);
        } else {
            panic!("expected DeviceOpUpdate, got {action:?}");
        }
    }

    // ── Device operations ─────────────────────────────────────────────────────

    fn run_device_op(backend: MockBackend, path: &Path, kind: DeviceOpKind) -> DeviceOp {
        run_device_op_with_priority(backend, path, kind, None)
    }

    fn run_device_op_with_priority(
        backend: MockBackend,
        path: &Path,
        kind: DeviceOpKind,
        priority: Option<i16>,
    ) -> DeviceOp {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::DeviceOp {
                path: path.to_path_buf(),
                kind,
                priority,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        match recv_action(&mut action_rx) {
            Action::DeviceOpUpdate(device_op) => device_op,
            other => panic!("expected DeviceOpUpdate, got {other:?}"),
        }
    }

    fn swap_file_in(directory: &TempDir) -> PathBuf {
        let path = directory.join("swapfile");
        std::fs::write(&path, b"swap").unwrap();
        path
    }

    #[rstest]
    #[case::explicit_priority(Some(100))]
    #[case::kernel_default(None)]
    fn activating_a_device_forwards_the_requested_priority(#[case] priority: Option<i16>) {
        let backend = MockBackend::healthy();
        let swap_on_calls = Arc::clone(&backend.swap_on_calls);

        let device_op = run_device_op_with_priority(
            backend,
            Path::new("/dev/sda2"),
            DeviceOpKind::On,
            priority,
        );

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(
            *swap_on_calls.lock().unwrap(),
            vec![(PathBuf::from("/dev/sda2"), priority)]
        );
    }

    #[test]
    fn reset_reactivates_the_device_with_its_priority() {
        let backend = MockBackend::healthy();
        let swap_on_calls = Arc::clone(&backend.swap_on_calls);
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);

        let device_op = run_device_op_with_priority(
            backend,
            Path::new("/dev/sda2"),
            DeviceOpKind::Reset,
            Some(100),
        );

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *swap_on_calls.lock().unwrap(),
            vec![(PathBuf::from("/dev/sda2"), Some(100))]
        );
    }

    #[test]
    fn device_op_error_sets_op_status_error() {
        let device_op = run_device_op(
            MockBackend::failing_swap_off(),
            Path::new("/dev/sda2"),
            DeviceOpKind::Off,
        );
        assert_eq!(
            device_op.status,
            OpStatus::Error("mock swapoff error".to_string())
        );
    }

    #[test]
    fn off_and_delete_keeps_file_when_swap_off_fails() {
        let directory = TempDir::new();
        let path = swap_file_in(&directory);

        let device_op = run_device_op(
            MockBackend::failing_swap_off(),
            &path,
            DeviceOpKind::OffAndDelete,
        );

        assert_eq!(
            device_op.status,
            OpStatus::Error("mock swapoff error".to_string())
        );
        assert!(path.exists());
    }

    #[test]
    fn off_and_delete_removes_file_after_successful_swap_off() {
        let directory = TempDir::new();
        let path = swap_file_in(&directory);
        let backend = MockBackend::healthy();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);

        let device_op = run_device_op(backend, &path, DeviceOpKind::OffAndDelete);

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 1);
        assert!(!path.exists());
    }

    #[test]
    fn delete_only_does_not_call_swap_off() {
        let directory = TempDir::new();
        let path = swap_file_in(&directory);
        let backend = MockBackend::healthy();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);

        let device_op = run_device_op(backend, &path, DeviceOpKind::DeleteOnly);

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 0);
        assert!(!path.exists());
    }

    #[test]
    fn delete_refuses_non_regular_file() {
        let directory = TempDir::new();
        let target = directory.join("not_a_file");
        std::fs::create_dir(&target).unwrap();

        let device_op = run_device_op(MockBackend::healthy(), &target, DeviceOpKind::DeleteOnly);

        assert!(
            matches!(&device_op.status, OpStatus::Error(message) if message.contains("not a regular file"))
        );
        assert!(target.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn delete_refuses_symlink_and_keeps_both_link_and_target() {
        let directory = TempDir::new();
        let real = swap_file_in(&directory);
        let link = directory.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let device_op = run_device_op(MockBackend::healthy(), &link, DeviceOpKind::DeleteOnly);

        assert!(
            matches!(&device_op.status, OpStatus::Error(message) if message.contains("not a regular file"))
        );
        assert!(real.exists());
        assert!(link.symlink_metadata().is_ok());
    }

    #[test]
    fn delete_reports_missing_file() {
        let directory = TempDir::new();

        let device_op = run_device_op(
            MockBackend::healthy(),
            &directory.join("missing"),
            DeviceOpKind::DeleteOnly,
        );

        assert!(matches!(device_op.status, OpStatus::Error(_)));
    }

    #[test]
    fn off_and_delete_refuses_non_regular_file_before_swap_off() {
        let directory = TempDir::new();
        let backend = MockBackend::healthy();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);

        let device_op = run_device_op(backend, directory.path(), DeviceOpKind::OffAndDelete);

        assert!(
            matches!(&device_op.status, OpStatus::Error(message) if message.contains("not a regular file"))
        );
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 0);
        assert!(directory.path().is_dir());
    }

    struct PanickingBackend;

    impl PlatformProvider for PanickingBackend {
        fn system_ram(&mut self) -> crate::platform::Result<SwapInfo> {
            panic!("simulated backend panic");
        }
        fn system_swap(&mut self) -> crate::platform::Result<SwapInfo> {
            panic!("simulated backend panic");
        }
        fn swap_devices(&mut self) -> crate::platform::Result<Vec<SwapDevice>> {
            panic!("simulated backend panic");
        }
        fn swap_on(&self, _device: &Path, _priority: Option<i16>) -> crate::platform::Result<()> {
            panic!("simulated backend panic");
        }
        fn swap_off(&self, _device: &Path) -> crate::platform::Result<()> {
            panic!("simulated backend panic");
        }
        fn kill_process(&self, _pid: u32) -> crate::platform::Result<()> {
            panic!("simulated backend panic");
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                can_swap_on: true,
                has_per_process: true,
            }
        }
    }

    #[test]
    fn send_reports_closed_bridge_after_the_backend_panics() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(PanickingBackend), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        assert!(matches!(
            recv_action(&mut action_rx),
            Action::CollectStarted
        ));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let error = loop {
            match bridge.send(PlatformCommand::Collect {
                include_processes: false,
            }) {
                Err(error) => break error,
                Ok(()) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "bridge kept accepting commands after its thread panicked"
                    );
                    std::thread::yield_now();
                }
            }
        };

        assert_eq!(error, BridgeClosed);
    }

    #[test]
    fn ensure_running_reports_closed_bridge_when_the_panic_hits_mid_collect() {
        let (bridge, mut action_rx) = start_bridge_with(Box::new(PanickingBackend));
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        assert!(matches!(
            recv_action(&mut action_rx),
            Action::CollectStarted
        ));
        // The channel closes once the panicking thread has unwound.
        assert!(action_rx.blocking_recv().is_none());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while bridge.ensure_running().is_ok() {
            assert!(
                std::time::Instant::now() < deadline,
                "bridge still reported running after its thread panicked"
            );
            std::thread::yield_now();
        }

        assert_eq!(bridge.ensure_running(), Err(BridgeClosed));
    }

    #[test]
    fn ensure_running_is_ok_while_the_thread_is_alive() {
        let (bridge, _action_rx) = start_bridge(MockBackend::healthy());
        assert_eq!(bridge.ensure_running(), Ok(()));
    }

    #[test]
    fn closed_bridge_error_describes_the_failure() {
        assert_eq!(
            BridgeClosed.to_string(),
            "platform thread stopped unexpectedly"
        );
    }

    #[test]
    fn shutdown_exits_thread() {
        let (action_tx, _action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
    }

    #[test]
    fn collect_emits_started_and_finished_around_snapshot() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);

        let first = recv_action(&mut action_rx);
        assert!(
            matches!(first, Action::CollectStarted),
            "expected CollectStarted, got {first:?}"
        );
        let second = recv_action(&mut action_rx);
        assert!(
            matches!(second, Action::UpdateSnapshot(_)),
            "expected UpdateSnapshot, got {second:?}"
        );
        let third = recv_action(&mut action_rx);
        assert!(
            matches!(third, Action::CollectFinished),
            "expected CollectFinished, got {third:?}"
        );
    }

    #[test]
    fn collect_error_still_emits_finished() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::failing()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);

        let first = recv_action(&mut action_rx);
        assert!(
            matches!(first, Action::CollectStarted),
            "expected CollectStarted, got {first:?}"
        );
        let second = recv_action(&mut action_rx);
        assert!(
            matches!(second, Action::SetError(_)),
            "expected SetError, got {second:?}"
        );
        let third = recv_action(&mut action_rx);
        assert!(
            matches!(third, Action::CollectFinished),
            "expected CollectFinished, got {third:?}"
        );
    }

    fn run_path_completions(partial: &str) -> Vec<Action> {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::ListPathCompletions {
                partial: partial.to_string(),
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        std::iter::from_fn(|| action_rx.blocking_recv()).collect()
    }

    #[test]
    fn path_completions_are_sent_as_set_completions_action() {
        let directory = TempDir::new();
        std::fs::write(directory.join("swap_b"), b"").unwrap();
        std::fs::write(directory.join("swap_a"), b"").unwrap();
        let partial = directory.join("swap").to_string_lossy().into_owned();

        let actions = run_path_completions(&partial);

        assert_eq!(actions.len(), 1, "unexpected actions: {actions:?}");
        assert!(
            matches!(
                &actions[0],
                Action::CreateSwapSetCompletions(items)
                    if *items == vec![
                        directory.join("swap_a").to_string_lossy().into_owned(),
                        directory.join("swap_b").to_string_lossy().into_owned(),
                    ]
            ),
            "unexpected action: {:?}",
            actions[0]
        );
    }

    #[test]
    fn path_completions_without_matches_send_nothing() {
        let directory = TempDir::new();
        let partial = directory.join("swap").to_string_lossy().into_owned();

        let actions = run_path_completions(&partial);

        assert!(actions.is_empty(), "unexpected actions: {actions:?}");
    }

    #[test]
    fn kill_process_sends_result() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::KillProcess { pid: 1234 })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);

        let action = recv_action(&mut action_rx);
        if let Action::KillProcessResult { pid, success, msg } = action {
            assert_eq!(pid, 1234);
            assert!(success);
            assert!(msg.is_none());
        } else {
            panic!("expected KillProcessResult, got {action:?}");
        }
    }

    async fn next_action(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Action {
        tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
            .await
            .expect("timed out waiting for an action")
            .expect("action channel closed")
    }

    fn assert_step_zero(action: Action, expected: StepStatus) {
        assert!(
            matches!(
                &action,
                Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                    step: StepId::DiskSpace,
                    status,
                }) if *status == expected
            ),
            "expected step 0 {expected:?}, got {action:?}"
        );
    }

    fn start_bridge(
        backend: MockBackend,
    ) -> (PlatformBridge, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        start_bridge_with(Box::new(backend))
    }

    fn start_bridge_with(
        backend: Box<dyn PlatformProvider>,
    ) -> (PlatformBridge, tokio::sync::mpsc::UnboundedReceiver<Action>) {
        let (action_tx, action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_backend(backend, action_tx);
        (bridge, action_rx)
    }

    fn create_swap_request() -> CreateSwapRequest {
        CreateSwapRequest {
            path: "/swapfile".into(),
            size_bytes: 1024,
            priority: SwapPriority::try_from(7).unwrap(),
            plan: CreateSwapPlan::Full {
                activate_after: true,
            },
        }
    }

    fn create_swap_command() -> PlatformCommand {
        PlatformCommand::CreateSwap(create_swap_request())
    }

    #[tokio::test]
    async fn create_swap_forwards_progress_actions() {
        let (bridge, mut action_rx) = start_bridge(MockBackend::healthy());

        bridge.send(create_swap_command()).unwrap();

        assert_step_zero(next_action(&mut action_rx).await, StepStatus::Running);
        assert_step_zero(next_action(&mut action_rx).await, StepStatus::Done);
    }

    #[tokio::test]
    async fn collect_completes_while_create_swap_is_running() {
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (bridge, mut action_rx) = start_bridge(MockBackend::with_create_swap_gate(release_rx));

        bridge.send(create_swap_command()).unwrap();
        assert_step_zero(next_action(&mut action_rx).await, StepStatus::Running);

        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
            })
            .unwrap();
        loop {
            // The creation job is still parked on its gate, so a snapshot here proves
            // the bridge thread was free to collect.
            if matches!(next_action(&mut action_rx).await, Action::UpdateSnapshot(_)) {
                break;
            }
        }

        release_tx.send(()).unwrap();
        loop {
            match next_action(&mut action_rx).await {
                Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                    step: StepId::DiskSpace,
                    status: StepStatus::Done,
                }) => break,
                Action::CollectStarted | Action::CollectFinished => {}
                other => panic!("unexpected action: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn create_swap_request_reaches_the_backend_unchanged() {
        let backend = MockBackend::healthy();
        let requests = Arc::clone(&backend.create_swap_requests);
        let (bridge, mut action_rx) = start_bridge(backend);

        bridge.send(create_swap_command()).unwrap();
        // The first progress action proves the backend already built the job.
        next_action(&mut action_rx).await;

        assert_eq!(
            *requests.lock().unwrap(),
            vec![CreateSwapRequest {
                path: "/swapfile".into(),
                size_bytes: 1024,
                priority: SwapPriority::try_from(7).unwrap(),
                plan: CreateSwapPlan::Full {
                    activate_after: true,
                },
            }]
        );
    }

    #[rstest]
    #[case::success(MockBackend::healthy())]
    #[case::failure(MockBackend::failing_swap_off())]
    fn device_op_invalidates_the_device_cache_whatever_the_outcome(#[case] backend: MockBackend) {
        let invalidations = Arc::clone(&backend.cache_invalidations);

        run_device_op(backend, Path::new("/dev/sda2"), DeviceOpKind::Off);

        assert_eq!(invalidations.load(Ordering::SeqCst), 1);
    }
}
