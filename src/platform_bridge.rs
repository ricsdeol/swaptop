use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::actions::{Action, DeviceOp, DeviceOpKind, DeviceOpRequest, OpStatus};
use crate::commands::PlatformCommand;
use crate::platform::path_completions::list_path_completions;
use crate::platform::{CreateSwapJob, MemSnapshot, PlatformError, PlatformProvider};

/// The bridge thread is gone (it panicked or already handled `Shutdown`), so commands go nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeClosed;

impl std::fmt::Display for BridgeClosed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("platform thread stopped unexpectedly")
    }
}

impl std::error::Error for BridgeClosed {}

/// How long shutdown waits for a cancelled create-swap job to remove its partial file.
const CREATE_SWAP_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// Extra time, past the create-swap grace, for the bridge thread to finish what it is doing.
const BRIDGE_EXIT_MARGIN: Duration = Duration::from_secs(1);

pub struct PlatformBridge {
    command_tx: std::sync::mpsc::Sender<PlatformCommand>,
    thread: std::thread::JoinHandle<()>,
    /// Never sent on: it disconnects when the bridge thread ends.
    finished_rx: std::sync::mpsc::Receiver<()>,
    exit_wait: Duration,
}

impl PlatformBridge {
    pub fn spawn_with_backend(
        backend: Box<dyn PlatformProvider>,
        action_tx: UnboundedSender<Action>,
    ) -> Self {
        Self::spawn_with_grace(backend, action_tx, CREATE_SWAP_SHUTDOWN_GRACE)
    }

    fn spawn_with_grace(
        mut backend: Box<dyn PlatformProvider>,
        action_tx: UnboundedSender<Action>,
        create_swap_grace: Duration,
    ) -> Self {
        let (command_tx, command_rx) = std::sync::mpsc::channel();
        let (finished_tx, finished_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let _finished_tx = finished_tx;
            let mut create_swap_jobs = CreateSwapJobs::default();
            while let Ok(command) = command_rx.recv() {
                match command {
                    PlatformCommand::Collect {
                        include_processes,
                        include_cgroups,
                    } => {
                        let _ = action_tx.send(Action::CollectStarted);
                        Self::handle_collect(
                            &mut *backend,
                            &action_tx,
                            include_processes,
                            include_cgroups,
                        );
                        let _ = action_tx.send(Action::CollectFinished);
                    }
                    PlatformCommand::DeviceOp(request) => {
                        Self::handle_device_op(&mut *backend, &action_tx, request);
                    }
                    PlatformCommand::CreateSwap(request) => {
                        create_swap_jobs.start(backend.prepare_create_swap(request), &action_tx);
                    }
                    PlatformCommand::KillProcess { pid } => {
                        let result = backend.kill_process(pid).map_err(|error| error.to_string());
                        let _ = action_tx.send(Action::KillProcessResult { pid, result });
                    }
                    PlatformCommand::ListPathCompletions { partial } => {
                        // Runs on the bridge thread: a slow network mount delays the next
                        // collect but never the input loop.
                        let completions = list_path_completions(&partial);
                        if !completions.is_empty() {
                            let _ = action_tx.send(Action::CreateSwapSetCompletions(completions));
                        }
                    }
                    PlatformCommand::LoadTuning => Self::send_tuning(&*backend, &action_tx),
                    PlatformCommand::ApplyTunables { changes } => {
                        let failures: Vec<String> = changes
                            .into_iter()
                            .filter_map(|change| backend.write_tunable(change).err())
                            .map(|error| error.to_string())
                            .collect();
                        if !failures.is_empty() {
                            let _ = action_tx.send(Action::SetError(failures.join("; ")));
                        }
                        Self::send_tuning(&*backend, &action_tx);
                    }
                    PlatformCommand::PersistTunable(change) => {
                        if let Err(error) = backend.persist_tunable(change) {
                            let _ = action_tx.send(Action::SetError(error.to_string()));
                        }
                        Self::send_tuning(&*backend, &action_tx);
                    }
                    PlatformCommand::Shutdown => break,
                }
            }
            create_swap_jobs.cancel_and_wait(create_swap_grace);
        });
        Self {
            command_tx,
            thread,
            finished_rx,
            exit_wait: create_swap_grace + BRIDGE_EXIT_MARGIN,
        }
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
        self.command_tx.send(command).map_err(|_| BridgeClosed)
    }

    /// Stops the bridge and waits for it, so a create-swap job gets to clean up before exit.
    /// The wait is bounded: a device op stuck in `swapoff` must not keep swaptop from exiting.
    pub fn shutdown(self) {
        let _ = self.command_tx.send(PlatformCommand::Shutdown);
        if let Err(RecvTimeoutError::Disconnected) = self.finished_rx.recv_timeout(self.exit_wait) {
            let _ = self.thread.join();
        }
    }

    fn handle_collect(
        backend: &mut dyn PlatformProvider,
        action_tx: &UnboundedSender<Action>,
        include_processes: bool,
        include_cgroups: bool,
    ) {
        let result: crate::platform::Result<MemSnapshot> = (|| {
            let ram = backend.system_ram()?;
            let swap = backend.system_swap()?;
            let devices = backend.swap_devices()?;
            let processes = if include_processes {
                backend.process_list(include_cgroups)?
            } else {
                vec![]
            };
            let kernel = backend.kernel_memory_stats();
            Ok(MemSnapshot {
                timestamp: std::time::Instant::now(),
                ram,
                swap,
                kernel,
                devices,
                processes,
                zswap: backend.zswap_status(),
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

    /// Reads the settings again after every change, so the screen shows what the kernel
    /// holds rather than what was asked for.
    fn send_tuning(backend: &dyn PlatformProvider, action_tx: &UnboundedSender<Action>) {
        let action = match backend.read_tuning() {
            Ok(snapshot) => Action::TuningLoaded(snapshot),
            Err(error) => Action::SetError(error.to_string()),
        };
        let _ = action_tx.send(action);
    }

    fn handle_device_op(
        backend: &mut dyn PlatformProvider,
        action_tx: &UnboundedSender<Action>,
        request: DeviceOpRequest,
    ) {
        let DeviceOpRequest {
            path,
            kind,
            priority,
        } = request;
        let result: Result<(), DeviceOpError> = match kind {
            DeviceOpKind::On => backend.swap_on(&path, priority).map_err(Into::into),
            DeviceOpKind::Off => backend.swap_off(&path).map_err(Into::into),
            DeviceOpKind::OffAndDelete => backend
                .check_swap_file_deletable(&path)
                .and_then(|()| backend.swap_off(&path))
                .map_err(DeviceOpError::from)
                .and_then(|()| {
                    backend
                        .delete_swap_file(&path)
                        .map_err(DeviceOpError::DeleteAfterDeactivate)
                }),
            DeviceOpKind::DeleteOnly => backend
                .delete_swap_file(&path)
                .map_err(DeviceOpError::Delete),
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

/// The create-swap jobs the bridge started, each on its own thread, and the token that
/// cancels them all on shutdown.
#[derive(Default)]
struct CreateSwapJobs {
    cancel: CancellationToken,
    running: Vec<RunningJob>,
}

struct RunningJob {
    thread: std::thread::JoinHandle<()>,
    /// Never sent on: it disconnects when the job thread ends, panic included.
    finished_rx: std::sync::mpsc::Receiver<()>,
}

impl CreateSwapJobs {
    fn start(&mut self, job: CreateSwapJob, action_tx: &UnboundedSender<Action>) {
        self.running.retain(|running| !running.thread.is_finished());
        let (finished_tx, finished_rx) = std::sync::mpsc::channel::<()>();
        let cancel = self.cancel.clone();
        let progress_action_tx = action_tx.clone();
        let thread = std::thread::spawn(move || {
            let _finished_tx = finished_tx;
            let mut report = |progress| {
                let _ = progress_action_tx.send(Action::CreateSwapProgress(progress));
            };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job(&cancel, &mut report);
            }));
            report(crate::platform::CreateSwapProgress::JobEnded);
        });
        self.running.push(RunningJob {
            thread,
            finished_rx,
        });
    }

    /// Bounded so a job stuck in a syscall cannot keep swaptop from exiting.
    fn cancel_and_wait(self, grace: Duration) {
        self.cancel.cancel();
        let deadline = Instant::now() + grace;
        for running in self.running {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if let Err(RecvTimeoutError::Disconnected) = running.finished_rx.recv_timeout(remaining)
            {
                let _ = running.thread.join();
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{
        Capabilities, CreateSwapJob, CreateSwapPlan, CreateSwapProgress, CreateSwapRequest,
        KernelMemoryStats, PlatformProvider, ProcessRow, StepId, StepStatus, SwapDevice, SwapInfo,
        SwapPriority, TunableChange, TunableId, TuningSnapshot, VmCounters,
    };
    use crate::test_support::TempDir;
    use rstest::rstest;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct MockBackend {
        ram: SwapInfo,
        swap: SwapInfo,
        devices: Vec<SwapDevice>,
        processes: Vec<ProcessRow>,
        kernel: KernelMemoryStats,
        zswap: Option<crate::platform::ZswapStatus>,
        fail: bool,
        fail_swap_off: bool,
        swap_off_calls: Arc<AtomicUsize>,
        swap_on_calls: Arc<Mutex<Vec<SwapOnCall>>>,
        cgroup_requests: Arc<Mutex<Vec<bool>>>,
        cache_invalidations: Arc<AtomicUsize>,
        create_swap_gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        create_swap_waits_for_cancel: bool,
        create_swap_panics: bool,
        swap_off_gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        create_swap_requests: Arc<Mutex<Vec<CreateSwapRequest>>>,
        refuse_deletion: bool,
        delete_calls: Arc<Mutex<Vec<PathBuf>>>,
        tunable_writes: Arc<Mutex<Vec<TunableChange>>>,
        persisted_tunables: Arc<Mutex<Vec<TunableChange>>>,
        refused_tunable: Option<TunableId>,
    }

    type SwapOnCall = (PathBuf, Option<i16>);

    impl MockBackend {
        fn healthy() -> Self {
            Self {
                ram: SwapInfo::new(16_000_000, 8_000_000),
                swap: SwapInfo::new(4_000_000, 1_000_000),
                devices: vec![],
                kernel: KernelMemoryStats::default(),
                processes: vec![ProcessRow {
                    pid: 1,
                    name: "init".into(),
                    exe_path: None,
                    user: "root".into(),
                    rss: 1024,
                    swap: 512,
                    cpu_percent: 0.5,
                    threads: 1,
                    status: 'S',
                    ..ProcessRow::default()
                }],
                zswap: None,
                fail: false,
                fail_swap_off: false,
                swap_off_calls: Arc::new(AtomicUsize::new(0)),
                swap_on_calls: Arc::default(),
                cgroup_requests: Arc::default(),
                cache_invalidations: Arc::new(AtomicUsize::new(0)),
                create_swap_gate: Mutex::new(None),
                create_swap_waits_for_cancel: false,
                create_swap_panics: false,
                swap_off_gate: Mutex::new(None),
                create_swap_requests: Arc::default(),
                refuse_deletion: false,
                delete_calls: Arc::default(),
                tunable_writes: Arc::default(),
                persisted_tunables: Arc::default(),
                refused_tunable: None,
            }
        }

        /// Refuses writes and saves of one setting, as a kernel without it would.
        fn refusing_tunable(id: TunableId) -> Self {
            Self {
                refused_tunable: Some(id),
                ..Self::healthy()
            }
        }

        /// The create-swap job reports its first step as running, then waits for `release`
        /// before reporting it done, so a test can observe the bridge mid-creation.
        fn with_create_swap_gate(release: std::sync::mpsc::Receiver<()>) -> Self {
            Self {
                create_swap_gate: Mutex::new(Some(release)),
                ..Self::healthy()
            }
        }

        /// The create-swap job runs until the bridge cancels it, then reports the cancellation.
        fn with_create_swap_waiting_for_cancel() -> Self {
            Self {
                create_swap_waits_for_cancel: true,
                ..Self::healthy()
            }
        }

        /// Treats every path as something other than a regular file.
        fn refusing_deletion() -> Self {
            Self {
                refuse_deletion: true,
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
        fn zswap_status(&mut self) -> Option<crate::platform::ZswapStatus> {
            self.zswap.clone()
        }
        fn process_list(
            &mut self,
            include_cgroups: bool,
        ) -> crate::platform::Result<Vec<ProcessRow>> {
            self.cgroup_requests.lock().unwrap().push(include_cgroups);
            Ok(self.processes.clone())
        }
        fn kernel_memory_stats(&self) -> KernelMemoryStats {
            self.kernel.clone()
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
            if let Some(release) = self.swap_off_gate.lock().unwrap().take() {
                let _ = release.recv();
            }
            if self.fail_swap_off {
                return Err(io::Error::other("mock swapoff error").into());
            }
            Ok(())
        }
        fn kill_process(&self, _pid: u32) -> crate::platform::Result<()> {
            if self.fail {
                return Err(PlatformError::Kill(io::Error::other("mock kill error")));
            }
            Ok(())
        }
        fn check_swap_file_deletable(&self, path: &Path) -> crate::platform::Result<()> {
            if self.refuse_deletion {
                return Err(PlatformError::NotRegularFile {
                    path: path.to_path_buf(),
                });
            }
            Ok(())
        }
        fn delete_swap_file(&self, path: &Path) -> crate::platform::Result<()> {
            self.check_swap_file_deletable(path)?;
            self.delete_calls.lock().unwrap().push(path.to_path_buf());
            Ok(())
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                can_swap_on: true,
                has_per_process: true,
            }
        }
        fn read_tuning(&self) -> crate::platform::Result<TuningSnapshot> {
            Ok(TuningSnapshot::default())
        }
        fn write_tunable(&self, change: TunableChange) -> crate::platform::Result<()> {
            if self.refused_tunable == Some(change.id) {
                return Err(io::Error::other("mock tunable error").into());
            }
            self.tunable_writes.lock().unwrap().push(change);
            Ok(())
        }
        fn persist_tunable(&self, change: TunableChange) -> crate::platform::Result<()> {
            if self.refused_tunable == Some(change.id) {
                return Err(io::Error::other("mock save error").into());
            }
            self.persisted_tunables.lock().unwrap().push(change);
            Ok(())
        }
        fn invalidate_device_cache(&self) {
            self.cache_invalidations.fetch_add(1, Ordering::SeqCst);
        }
        fn prepare_create_swap(&self, request: CreateSwapRequest) -> CreateSwapJob {
            self.create_swap_requests.lock().unwrap().push(request);
            if self.create_swap_panics {
                return Box::new(|_cancel, report| {
                    report(CreateSwapProgress::StepUpdate {
                        step: StepId::TargetFile,
                        status: StepStatus::Running,
                    });
                    panic!("create swap job crashed");
                });
            }
            if self.create_swap_waits_for_cancel {
                return Box::new(|cancel, report| {
                    report(CreateSwapProgress::StepUpdate {
                        step: StepId::TargetFile,
                        status: StepStatus::Running,
                    });
                    futures::executor::block_on(cancel.cancelled());
                    report(CreateSwapProgress::StepUpdate {
                        step: StepId::TargetFile,
                        status: StepStatus::Error("cancelled".to_string()),
                    });
                });
            }
            let gate = self.create_swap_gate.lock().unwrap().take();
            Box::new(move |_cancel, report| {
                report(CreateSwapProgress::StepUpdate {
                    step: StepId::TargetFile,
                    status: StepStatus::Running,
                });
                if let Some(release) = gate {
                    let _ = release.recv();
                }
                report(CreateSwapProgress::StepUpdate {
                    step: StepId::TargetFile,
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
                include_cgroups: false,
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
    fn collect_carries_the_zswap_status_into_the_snapshot() {
        let zswap = crate::platform::ZswapStatus {
            enabled: true,
            compressor: Some("zstd".into()),
            max_pool_percent: Some(20),
            pool: Some(1024),
            stored: Some(4096),
        };
        let backend = MockBackend {
            zswap: Some(zswap.clone()),
            ..MockBackend::healthy()
        };
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
                include_cgroups: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        let _started = recv_action(&mut action_rx);

        let Action::UpdateSnapshot(snapshot) = recv_action(&mut action_rx) else {
            panic!("expected a snapshot");
        };

        assert_eq!(snapshot.zswap, Some(zswap));
    }

    #[test]
    fn collect_forwards_the_cgroup_request_to_the_backend() {
        let (action_tx, _action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend::healthy();
        let cgroup_requests = backend.cgroup_requests.clone();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        for include_cgroups in [true, false] {
            bridge
                .send(PlatformCommand::Collect {
                    include_processes: true,
                    include_cgroups,
                })
                .unwrap();
        }
        bridge.shutdown();

        assert_eq!(*cgroup_requests.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn collect_includes_processes_when_requested() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: true,
                include_cgroups: false,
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
    fn collect_forwards_the_kernel_memory_stats() {
        let kernel = KernelMemoryStats {
            available: Some(123),
            counters: Some(VmCounters {
                swap_in: 1,
                swap_out: 2,
                major_faults: 3,
            }),
            page_size: 16384,
            ..KernelMemoryStats::default()
        };
        let backend = MockBackend {
            kernel: kernel.clone(),
            ..MockBackend::healthy()
        };
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
                include_cgroups: false,
            })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        let _started = recv_action(&mut action_rx);
        let action = recv_action(&mut action_rx);
        if let Action::UpdateSnapshot(snapshot) = action {
            assert_eq!(snapshot.kernel, kernel);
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
                include_cgroups: false,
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
                include_cgroups: false,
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
            .send(PlatformCommand::DeviceOp(DeviceOpRequest {
                path: "/dev/sda2".into(),
                kind: DeviceOpKind::On,
                priority: None,
            }))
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
            .send(PlatformCommand::DeviceOp(DeviceOpRequest {
                path: path.to_path_buf(),
                kind,
                priority,
            }))
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);
        match recv_action(&mut action_rx) {
            Action::DeviceOpUpdate(device_op) => device_op,
            other => panic!("expected DeviceOpUpdate, got {other:?}"),
        }
    }

    #[test]
    fn off_and_delete_keeps_file_when_swap_off_fails() {
        let backend = MockBackend::failing_swap_off();
        let delete_calls = Arc::clone(&backend.delete_calls);

        let device_op = run_device_op(backend, Path::new("/swapfile"), DeviceOpKind::OffAndDelete);

        assert_eq!(
            device_op.status,
            OpStatus::Error("mock swapoff error".to_string())
        );
        assert!(delete_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn off_and_delete_deletes_the_file_after_a_successful_swap_off() {
        let backend = MockBackend::healthy();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);
        let delete_calls = Arc::clone(&backend.delete_calls);

        let device_op = run_device_op(backend, Path::new("/swapfile"), DeviceOpKind::OffAndDelete);

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *delete_calls.lock().unwrap(),
            vec![PathBuf::from("/swapfile")]
        );
    }

    #[test]
    fn delete_only_asks_the_backend_to_delete_without_swap_off() {
        let backend = MockBackend::healthy();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);
        let delete_calls = Arc::clone(&backend.delete_calls);

        let device_op = run_device_op(backend, Path::new("/swapfile"), DeviceOpKind::DeleteOnly);

        assert_eq!(device_op.status, OpStatus::Done);
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            *delete_calls.lock().unwrap(),
            vec![PathBuf::from("/swapfile")]
        );
    }

    #[test]
    fn delete_only_reports_the_backend_refusal() {
        let device_op = run_device_op(
            MockBackend::refusing_deletion(),
            Path::new("/dev/sda2"),
            DeviceOpKind::DeleteOnly,
        );

        assert_eq!(
            device_op.status,
            OpStatus::Error(
                "delete failed: refusing to delete /dev/sda2: not a regular file".to_string()
            )
        );
    }

    #[test]
    fn off_and_delete_refuses_a_non_regular_file_before_swap_off() {
        let backend = MockBackend::refusing_deletion();
        let swap_off_calls = Arc::clone(&backend.swap_off_calls);
        let delete_calls = Arc::clone(&backend.delete_calls);

        let device_op = run_device_op(backend, Path::new("/dev/sda2"), DeviceOpKind::OffAndDelete);

        assert_eq!(
            device_op.status,
            OpStatus::Error("refusing to delete /dev/sda2: not a regular file".to_string())
        );
        assert_eq!(swap_off_calls.load(Ordering::SeqCst), 0);
        assert!(delete_calls.lock().unwrap().is_empty());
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
                include_cgroups: false,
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
                include_cgroups: false,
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
                include_cgroups: false,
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
                include_cgroups: false,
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
                include_cgroups: false,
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
        assert!(
            matches!(
                action,
                Action::KillProcessResult {
                    pid: 1234,
                    result: Ok(())
                }
            ),
            "expected a successful KillProcessResult, got {action:?}"
        );
    }

    #[test]
    fn failed_kill_sends_the_error_text() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::failing()), action_tx);
        bridge
            .send(PlatformCommand::KillProcess { pid: 1234 })
            .unwrap();
        bridge.send(PlatformCommand::Shutdown).unwrap();
        drop(bridge);

        let action = recv_action(&mut action_rx);
        assert!(
            matches!(
                &action,
                Action::KillProcessResult { pid: 1234, result: Err(message) }
                    if message == "kill failed: mock kill error"
            ),
            "expected a failed KillProcessResult, got {action:?}"
        );
    }

    async fn next_action(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Action {
        tokio::time::timeout(std::time::Duration::from_secs(5), receiver.recv())
            .await
            .expect("timed out waiting for an action")
            .expect("action channel closed")
    }

    fn assert_first_step(action: Action, expected: StepStatus) {
        assert!(
            matches!(
                &action,
                Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                    step: StepId::TargetFile,
                    status,
                }) if *status == expected
            ),
            "expected first step {expected:?}, got {action:?}"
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

        assert_first_step(next_action(&mut action_rx).await, StepStatus::Running);
        assert_first_step(next_action(&mut action_rx).await, StepStatus::Done);
    }

    #[tokio::test]
    async fn a_finished_create_swap_job_reports_that_it_ended() {
        let (bridge, mut action_rx) = start_bridge(MockBackend::healthy());

        bridge.send(create_swap_command()).unwrap();

        assert_first_step(next_action(&mut action_rx).await, StepStatus::Running);
        assert_first_step(next_action(&mut action_rx).await, StepStatus::Done);
        assert!(matches!(
            next_action(&mut action_rx).await,
            Action::CreateSwapProgress(CreateSwapProgress::JobEnded)
        ));
    }

    #[tokio::test]
    async fn a_create_swap_job_that_panics_still_reports_that_it_ended() {
        let backend = MockBackend {
            create_swap_panics: true,
            ..MockBackend::healthy()
        };
        let (bridge, mut action_rx) = start_bridge(backend);

        bridge.send(create_swap_command()).unwrap();

        assert_first_step(next_action(&mut action_rx).await, StepStatus::Running);
        assert!(matches!(
            next_action(&mut action_rx).await,
            Action::CreateSwapProgress(CreateSwapProgress::JobEnded)
        ));
    }

    #[tokio::test]
    async fn collect_completes_while_create_swap_is_running() {
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (bridge, mut action_rx) = start_bridge(MockBackend::with_create_swap_gate(release_rx));

        bridge.send(create_swap_command()).unwrap();
        assert_first_step(next_action(&mut action_rx).await, StepStatus::Running);

        bridge
            .send(PlatformCommand::Collect {
                include_processes: false,
                include_cgroups: false,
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
                    step: StepId::TargetFile,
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

    fn first_step(status: StepStatus) -> impl Fn(&Action) -> bool {
        move |action| {
            matches!(
                action,
                Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                    step: StepId::TargetFile,
                    status: reported,
                }) if *reported == status
            )
        }
    }

    #[test]
    fn shutdown_cancels_a_running_creation_and_waits_for_it_to_finish() {
        let (bridge, mut action_rx) =
            start_bridge(MockBackend::with_create_swap_waiting_for_cancel());
        bridge.send(create_swap_command()).unwrap();
        assert!(first_step(StepStatus::Running)(&recv_action(
            &mut action_rx
        )));

        bridge.shutdown();

        let reported_after_cancel = action_rx.try_recv();
        assert!(
            reported_after_cancel
                .as_ref()
                .is_ok_and(first_step(StepStatus::Error("cancelled".to_string()))),
            "got {reported_after_cancel:?}"
        );
    }

    #[test]
    fn shutdown_gives_up_on_a_creation_that_outlives_the_grace_period() {
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = PlatformBridge::spawn_with_grace(
            Box::new(MockBackend::with_create_swap_gate(release_rx)),
            action_tx,
            std::time::Duration::ZERO,
        );
        bridge.send(create_swap_command()).unwrap();
        assert!(first_step(StepStatus::Running)(&recv_action(
            &mut action_rx
        )));

        let (shut_down_tx, shut_down_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            bridge.shutdown();
            let _ = shut_down_tx.send(());
        });

        let returned = shut_down_rx.recv_timeout(std::time::Duration::from_secs(5));
        release_tx.send(()).unwrap();
        assert!(
            returned.is_ok(),
            "shutdown waited for a job that ignores cancellation"
        );
        assert!(first_step(StepStatus::Done)(&recv_action(&mut action_rx)));
    }

    #[test]
    fn shutdown_does_not_wait_forever_for_a_device_op_stuck_in_swapoff() {
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (action_tx, _action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend {
            swap_off_gate: Mutex::new(Some(release_rx)),
            ..MockBackend::healthy()
        };
        let bridge = PlatformBridge::spawn_with_grace(
            Box::new(backend),
            action_tx,
            std::time::Duration::ZERO,
        );
        bridge
            .send(PlatformCommand::DeviceOp(DeviceOpRequest {
                path: "/dev/sda2".into(),
                kind: DeviceOpKind::Off,
                priority: None,
            }))
            .unwrap();

        let (shut_down_tx, shut_down_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            bridge.shutdown();
            let _ = shut_down_tx.send(());
        });

        let returned = shut_down_rx.recv_timeout(std::time::Duration::from_secs(5));
        release_tx.send(()).unwrap();
        assert!(returned.is_ok(), "shutdown waited for a blocked swapoff");
    }

    #[rstest]
    #[case::success(MockBackend::healthy())]
    #[case::failure(MockBackend::failing_swap_off())]
    fn device_op_invalidates_the_device_cache_whatever_the_outcome(#[case] backend: MockBackend) {
        let invalidations = Arc::clone(&backend.cache_invalidations);

        run_device_op(backend, Path::new("/dev/sda2"), DeviceOpKind::Off);

        assert_eq!(invalidations.load(Ordering::SeqCst), 1);
    }

    fn change(id: TunableId, value: i64) -> TunableChange {
        TunableChange { id, value }
    }

    fn drain(
        bridge: PlatformBridge,
        action_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
    ) -> Vec<Action> {
        bridge.shutdown();
        std::iter::from_fn(|| action_rx.try_recv().ok()).collect()
    }

    #[test]
    fn load_tuning_sends_the_snapshot() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge =
            PlatformBridge::spawn_with_backend(Box::new(MockBackend::healthy()), action_tx);
        bridge.send(PlatformCommand::LoadTuning).unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert!(
            matches!(actions.as_slice(), [Action::TuningLoaded(_)]),
            "{actions:?}"
        );
    }

    #[test]
    fn unsupported_platforms_report_why_tuning_is_empty() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = crate::platform::unsupported::UnsupportedBackend::new("no", true);
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge.send(PlatformCommand::LoadTuning).unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert!(
            matches!(actions.as_slice(), [Action::SetError(message)] if message == "kernel tuning is not supported on this platform"),
            "{actions:?}"
        );
    }

    #[test]
    fn applying_changes_writes_each_one_then_reloads() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend::healthy();
        let writes = backend.tunable_writes.clone();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        let changes = vec![
            change(TunableId::Swappiness, 10),
            change(TunableId::PageCluster, 0),
        ];
        bridge
            .send(PlatformCommand::ApplyTunables {
                changes: changes.clone(),
            })
            .unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert_eq!(*writes.lock().unwrap(), changes);
        assert!(
            matches!(actions.as_slice(), [Action::TuningLoaded(_)]),
            "{actions:?}"
        );
    }

    #[test]
    fn a_refused_change_reports_the_error_and_still_applies_the_others() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend::refusing_tunable(TunableId::Swappiness);
        let writes = backend.tunable_writes.clone();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::ApplyTunables {
                changes: vec![
                    change(TunableId::Swappiness, 10),
                    change(TunableId::PageCluster, 0),
                ],
            })
            .unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert_eq!(*writes.lock().unwrap(), [change(TunableId::PageCluster, 0)]);
        assert!(
            matches!(actions.as_slice(), [Action::SetError(message), Action::TuningLoaded(_)] if message.contains("mock tunable error")),
            "{actions:?}"
        );
    }

    #[test]
    fn persisting_saves_the_change_without_applying_it_and_reloads() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend::healthy();
        let writes = backend.tunable_writes.clone();
        let saved = backend.persisted_tunables.clone();
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::PersistTunable(change(
                TunableId::Swappiness,
                10,
            )))
            .unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert_eq!(*saved.lock().unwrap(), [change(TunableId::Swappiness, 10)]);
        assert!(writes.lock().unwrap().is_empty());
        assert!(
            matches!(actions.as_slice(), [Action::TuningLoaded(_)]),
            "{actions:?}"
        );
    }

    #[test]
    fn a_failed_save_reports_the_error_before_the_reload() {
        let (action_tx, mut action_rx) = tokio::sync::mpsc::unbounded_channel();
        let backend = MockBackend::refusing_tunable(TunableId::Swappiness);
        let bridge = PlatformBridge::spawn_with_backend(Box::new(backend), action_tx);
        bridge
            .send(PlatformCommand::PersistTunable(change(
                TunableId::Swappiness,
                10,
            )))
            .unwrap();

        let actions = drain(bridge, &mut action_rx);

        assert!(
            matches!(actions.as_slice(), [Action::SetError(message), Action::TuningLoaded(_)] if message.contains("mock save error")),
            "{actions:?}"
        );
    }
}
