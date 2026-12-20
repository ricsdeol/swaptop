# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
rtk cargo build                   # build debug
rtk cargo build --release         # build release
rtk cargo run                     # run (requires Linux for full functionality)
rtk cargo test                    # run all tests
rtk cargo test <test_name>        # run a single test
rtk cargo clippy --all-targets -- -D warnings   # lint
rtk cargo fmt                     # format
bin/release --dry-run             # simulate the release flow (needs a clean git tree)
```

## Project: swaptop

TUI swap/memory manager for Linux (primary target), inspired by `htop`/`btop`. Built with Ratatui + crossterm + tokio.

## Architecture

### Data flow

```
User keypress / 1s tick (Action::Tick) / bridge result
  → input::resolve_key(KeyEvent, &KeyContext) → Option<Action>  (keys only)
  → main.rs dispatches Action to AppState::handle_action() → Option<PlatformCommand>
    [reducer, pure, no I/O: it decides the effect, returns it as data]
  → main.rs forwards the returned PlatformCommand to the bridge, nothing else
  → PlatformBridge (dedicated std::thread) calls PlatformProvider methods
  → bridge sends result Actions back via tokio::sync::mpsc → reducer updates state
  → ui/ reads &AppState when a frame is due (on demand, capped at 30fps) — render only, no mutations
```

### Layer rules

| Layer | May call | Must NOT call |
|-------|----------|---------------|
| `ui/` | read `&AppState` | mutate state, call platform, send commands |
| `input.rs` | return `Option<Action>` | lock mutex, do I/O, call platform |
| `app/` (reducer) | mutate `AppState`, return `Option<PlatformCommand>` | do I/O, call platform, send commands |
| `main.rs` | own `AppState`, dispatch `Action`, forward the returned `PlatformCommand` | decide effects; call `PlatformProvider` only for the one-time startup snapshot, before the bridge starts |
| `platform_bridge.rs` | call `PlatformProvider`, send `Action` | read `AppState`, touch UI |
| `platform/` | system calls, `/proc`, `nix` | know about `Action`, `AppState`, UI |

### Modules

- **`main.rs`** — `run` owns the `AppState` (no mutex). `tokio::select!` with 5 arms: shutdown breaks the loop, frame_tick draws and continues, and action_rx, tick and key events each become one `Action`. The arms are: shutdown, action_rx, tick (1s → `bridge.ensure_running()?`, then `Action::Tick`), frame_tick (30fps cap → sends `state.due_command(now)` to the bridge when something is due, then draws only when `state.take_redraw()` is true), events (key → `request_redraw` + resolve, resize → `request_redraw`). `handle_action` marks `needs_redraw` for every action, Tick included, so the uptime and device-op clocks still move once a second. The action goes to `handle_action`, and the returned `PlatformCommand`, if any, goes to the bridge. After `run` returns (quit, signal or error) `main` restores the terminal and then calls `bridge.shutdown()`, which sends `Shutdown` and waits for the bridge thread for at most the create-swap grace plus `BRIDGE_EXIT_MARGIN` (1s), so a device op stuck in `swapoff` cannot block the exit.
- **`cli.rs`** — `parse_args` turns the first argument into a `CliRequest` (`RunTui`, `PrintVersion`, `PrintHelp`, `UnknownArgument`); `main` prints help or version and exits 0, and exits 2 on an unknown argument, before the terminal is touched.
- **`commands.rs`** — `PlatformCommand` (`Collect { include_processes, include_cgroups }`, `DeviceOp(DeviceOpRequest)`, `CreateSwap(CreateSwapRequest)`, `KillProcess`, `ListPathCompletions`, `InspectSwapTarget { path }`, `PersistNewSwap { path, priority }`, `LoadTuning`, `ApplyTunables { changes }`, `PersistTunable(change)`, `Shutdown`): plain data the reducer returns and the bridge runs. `Tick` yields `Collect` only when no collection is pending, with `include_processes` true on the Processes tab and `include_cgroups` true only there and only while the cgroup grouping is active.
- **`platform_bridge.rs`** — owns `Box<dyn PlatformProvider>` on a `std::thread`. Receives `PlatformCommand` via `std::sync::mpsc`. Sends `Action`s back via `tokio::sync::mpsc`. Emits `CollectStarted`/`CollectFinished` around collect. `send` returns `Err(BridgeClosed)` once the thread is gone, and `main` then exits with an error. Each create-swap runs on its own thread from the backend's `prepare_create_swap` job; the bridge keeps the `JoinHandle`s (`CreateSwapJobs`) and one `CancellationToken` shared with every job. On `Shutdown`, or when the command channel closes, it cancels the token and waits for the jobs for at most `CREATE_SWAP_SHUTDOWN_GRACE` (2s), so a job stuck in a syscall cannot block the exit. Each job thread ends by sending `CreateSwapProgress::JobEnded`, panic included (`catch_unwind`), and the reducer marks a still-running step as failed so the wizard cannot stay stuck. The bridge does no filesystem I/O: deleting a swap file goes through the trait. After each `UpdateSnapshot` of a collect it sends `Action::UpdateBootOrigins` when the backend could read the boot configuration (`boot_origins`). `InspectSwapTarget` answers with `Action::CreateSwapTargetInspected`; `PersistNewSwap` runs `persist_swap` and answers with the `StepId::Fstab` update of the wizard, counting an already listed file as done. `AddToFstab`, `RemoveFromFstab` and the two delete kinds that also clean fstab run as device ops, so they share the status, the error text and the cache invalidation.
- **`platform/error.rs`** — `PlatformError` (`thiserror`): io, `Swapon`/`Swapoff`/`Kill` with the syscall error, `SignalRefused`, `InsufficientSpace { required, available }`, `Mkswap(CommandError)`, target checks, `NotRegularFile`, `Cancelled`, `Unsupported`, `Fstab(FstabRefusal)`, `FstabIo`, `FstabIsSymlink`. `platform::Result<T>` uses it. The bridge and the create-swap step runner turn it into text only where the UI shows a message (`OpStatus::Error`, `StepStatus::Error`, `SetError`); `color_eyre` lives only in `main.rs`.
- **`platform/mod.rs`** — `running_as_root()` (`geteuid` behind `cfg(unix)`, read once by `main`) and the `PlatformProvider` trait. Methods: `system_ram`, `system_swap`, `swap_devices`, `kernel_memory_stats` (default: nothing known), `process_list(include_cgroups)`, `swap_on(path, priority)`, `swap_off`, `swap_reset(path, priority)`, `kill_process` (refuses pid 0, 1, swaptop itself and pids beyond `i32`), `boot_origins(&[SwapDevice])` (`None` when it cannot tell), `persist_swap(path, priority)` and `unpersist_swap(path)` (fstab edits; default `Unsupported`), `inspect_swap_target(path)` (filesystem, free space, what is at the path, btrfs `nodatacow`; default knows nothing), `check_swap_file_deletable` and `delete_swap_file` (regular files only, symlinks, directories and devices refused; default `Unsupported`, so the stubs refuse), `zswap_status` (default `None`, never an error), `capabilities`, `invalidate_device_cache`, `read_tuning`, `write_tunable` and `persist_tunable` (default `Unsupported`, so the stubs refuse), `prepare_create_swap(CreateSwapRequest) -> CreateSwapJob` (the job receives a `&CancellationToken` and checks it before each step and each zero-fill block; cancelled, it reports `PlatformError::Cancelled` on the current step and its guard removes the file this run created). Returns data types only — no `Action`, no `AppState`.
- **`platform/types.rs`** — `KernelMemoryStats { available, pressure: Option<MemoryPressure>, counters: Option<VmCounters>, page_size }` (carried by `MemSnapshot.kernel`; `available`, `pressure` and `counters` are `None` when the kernel does not expose them, `page_size` falls back to 4096), `SwapInfo`, `SwapDevice`, `ProcessRow`, `MemSnapshot`, `StepStatus`, `StepId` (wizard steps in run order, `TargetFile` before `DiskSpace` so an existing swap file can be activated on a full disk, and `Fstab` last, run by the bridge and listed only when "On boot" is ticked; `ALL` + `label()`), `SwapPriority` (-1..=32767, user input only; kernel-assigned priorities like -2 stay `i16`), `CreateSwapRequest` + `CreateSwapPlan { Full { activate_after }, ActivateOnly }` (validated by the reducer), `CreateSwapProgress`. `SwapDevice::inactive(path, total, kind)` builds a device found by header probe. `SwapDevice.compressed: Option<CompressedSwap>` (zram only: `original`, `ram_used`, `disksize`, `algorithm`, `incompressible`, with `ratio()` = original / ram_used and `saved()`) and `MemSnapshot.zswap: Option<ZswapStatus>` carry the compressed-swap figures; every field that sysfs did not give is `None`.
- **`platform/tuning/`** — pure, no I/O. `mod.rs`: `TunableId`, the static `TUNABLES` table (`Tunable`: name, source `Sysctl` or `Zswap`, optional `ValueRange`, default, explanation with a zram and a no-zram note), `Tunable::parse` (range check, `TunableRejected`), `TuningSnapshot`/`TunableReading`, `TunableChange`. `persisted.rs`: `resolve_persisted` (the `sysctl.d(5)` precedence over `SysctlFile` values, globs and `-key` exclusions included, plus `/proc/cmdline` for zswap; `/etc/sysctl.conf` is not read by `systemd-sysctl`), `merge_assignment` (edits `90-swaptop.conf` keeping other lines) and `overriding_file`. zswap settings have no range and are read-only.
- **`platform/fstab.rs`** — the fstab as pure functions over bytes: `parse` (swap lines only), `entries_for(device, resolve)`, `swap_line`, `with_swap_entry`, `without_swap_entry`, and `FstabRefusal` (already listed, listed with another spec, not listed, ambiguous, unwritable path). Every other byte is copied as it was; which device a spec names is the caller's `resolve` closure. ADR 0003.
- **`platform/boot.rs`** — `BootOrigin` (`Fstab { line }`, `ZramGenerator`, `SystemdUnit { unit }`) and `BootOrigins` (by device path). **`platform/swap_target.rs`** — `TargetInspection`, `ExistingTarget` and `required_space` (the 10% margin the wizard and the backend both use).
- **`platform/swap_discovery.rs`** — `is_swap_header(&[u8])` and `has_swap_magic(&mut File)` (the one header probe used by file discovery, `/dev` probing and the create-swap target check), plus inactive swap-file discovery by name pattern
- **`platform/unsupported.rs`** — `UnsupportedBackend::new(reason, can_swap_on)`, the one stub for macOS, Windows, FreeBSD and OpenBSD, chosen by `#[cfg(target_os)]` in the factory. It also compiles under `cfg(test)` on Linux, so its tests run here. `platform/linux/` and `swap_discovery` compile only on Linux, `nix` is a `cfg(unix)` dependency and `shutdown.rs` falls back to `ctrl_c` off Unix. Only the Linux target is checked locally.
- **`platform/factory.rs`** — `detect() -> Box<dyn PlatformProvider>` via `#[cfg(target_os)]`
- **`platform/linux/kernel_stats.rs`** — pure parsers `parse_pressure` (`/proc/pressure/memory`, both `some` and `full` required) and `parse_vm_counters` (`pswpin`, `pswpout`, `pgmajfault` from `/proc/vmstat`, all three required), `read()` and the page size. `PlatformProvider::kernel_memory_stats` has an empty default, so the stubs report nothing; `LinuxBackend` fills `available` from the sysinfo memory refresh (`MemAvailable`).
- **`platform/linux/`** — `LinuxBackend` impl, `compressed_swap.rs` (pure parsers for `mm_stat`, `comp_algorithm`, the zswap parameters and `Zswap:`/`Zswapped:` of `/proc/meminfo`, plus the readers that take the sysfs directory as an argument so tests use a `TempDir`; `swap_devices` fills `compressed` for each zram device on every collect, the page size for `huge_pages` comes from `sysconf`), `proc_reader.rs` (`/proc` collection, one `read_process` per pid: `status`, `stat`, `exe`, `oom_score`, plus `cgroup` when asked; `parse_cgroup` takes the `0::` line, else `name=systemd`), `create_swap.rs` (step runner: `run_step` with `check_target`, `check_space_and_pick_allocator`, `build_swap_file` and `activate`; `Filesystem::{Named, Unknown}` picks the allocator), `swap_syscalls.rs` (`swapon`/`swapoff` wrappers, `c_path` keeps non-UTF-8 path bytes), `inactive_cache.rs` (`InactiveDeviceCache`, the 15s cache of the inactive-device scan), `boot_origin.rs` (fstab matching through `/dev/disk/by-*` skipping `noauto` lines, zram-generator sections and enabled `.swap` units following the load path and masking of systemd.unit(5) and zram-generator.conf(5); the unit and generator scan is cached 15s, fstab is read every collect), `atomic_write.rs` (`replace`: exclusive temporary file in the same directory, mode and optional owner, fsync, rename, directory fsync; shared by Tuning's `90-swaptop.conf` and the fstab), `fstab_file.rs` (the fstab edit on top of it, see ADR 0003, with `/etc/fstab.swaptop.bak` once per session and a symlinked fstab refused), `target_inspection.rs` (the wizard's hints from `/proc/mounts`, `statvfs`, the swap header and the btrfs `nodatacow` ioctl), `tuning.rs` (`TuningPaths`: every path tuning touches, so tests use a `TempDir`; `read`, `write` to `/proc/sys` without `create`, `persist` to `/etc/sysctl.d/90-swaptop.conf` via temp file, `fsync`, `rename`, `fsync` of the directory)
- **`app/`** — `AppState` struct + `handle_action()` reducer (pure, no I/O). `AppState::new(capabilities, is_root)` takes root status from `main`. Split by domain:
  - `mod.rs` — struct, constructor, dispatcher, `Overlay`, `RunningDeviceOp { operation, started }`, cross-cutting helpers. `set_error(message)` is the one way to record an error; `clear_stale_errors` (in `snapshot.rs`) clears it once it expires.
  - `Overlay` holds the one modal or exclusive mode that owns the keyboard: `None`, `Filter`, `ConfirmDeviceOp(DeviceOpRequest)`, `ConfirmOffDelete`, `CreateSwap(Box<CreateSwapModal>)`, `ProcessDetail { pid, confirm_kill }`, `TuningEdit(String)` (the value being typed on the Tuning tab). `open_overlay` is a no-op while another is open (first wins); `close_overlay_if` closes only the matching variant. `filter_text` stays outside, so the filter survives leaving the filter mode.
  - `snapshot.rs` — `UpdateSnapshot` orchestrator with domain callbacks. It destructures the `MemSnapshot` and moves `devices`/`processes` into the state (no clone); `kernel` feeds `health` and `verdict` (recomputed every snapshot); `current` keeps only `MemoryUsage { ram, swap, available }`.
  - `memory_health.rs` — `MemoryHealth` (`AppState.health`): the latest PSI, the swap rates and the series behind the sparklines, capped like `UsageHistory`. Rates are counter delta over elapsed time; no rate on the first sample, on a counter that went backwards (baseline restarts) or when samples are under `MIN_RATE_INTERVAL` (500 ms) apart (the sample is skipped and the baseline kept). A counter ring of about 60s gives `SwapActivity`: `latest` (last interval, what the boxes show), `average` over `AVERAGE_WINDOW` (10s, what the verdict reads) and the pages swapped in over up to `READ_BACK_WINDOW` (60s).
  - `verdict.rs` — `Verdict::assess(health, swap)`, pure: worst rule first (`Exhausting`, high PSI, watch, then ok). The thresholds are `pub const`s here and only here (`SWAP_IN_WATCH_PAGES_PER_SEC`, `PSI_SOME_WATCH_PERCENT`, `PSI_SOME_HIGH_PERCENT`, `PSI_FULL_HIGH_PERCENT`, `EXHAUSTION_MINUTES`), for the UI and the help (#18) to reuse. It yields a `PressureLevel` and a `VerdictKind`; the wording lives in `ui/health.rs`. The reducer recomputes it into `AppState.verdict` on every snapshot.
  - `overflow.rs` — `find_overflow(&[SwapDevice]) -> Option<Overflow { full, next }>`: pure, `full` are the devices of the highest active priority at 95% or more, `next` the rest of that tier or, when it is all full, the best lower tier with room (both are lists, ties included). Used by the Devices details and by the "zram full" hint on the Overview swap gauge.
  - `usage_history.rs` — `UsageHistory`: chart points (seconds since start, percent) built once per snapshot and rescaled when the total changes; the overview chart only borrows `points()`.
  - `devices.rs` — device navigation, operations, confirmations
  - `processes.rs` — table navigation, sorting, filtering. `processes` and `filter_text` are private: `visible_rows` (indices that pass the filter) is rebuilt by `refresh_visible_rows` at the end of `sort_processes` and on each filter edit, so `visible_rows()`/`filtered_len()` never filter during render.
  - `process_groups.rs` — pure pieces of the Processes table: `swap_rate` (bytes/s from the last two samples of a process's swap history, `None` with fewer than two or more than 5s apart), `compare_rates` (missing rate always last), `GroupBy { None, App, User, Cgroup }`, `ProcessGroup`, `VisibleRow { Group(i), Process(i) }`, `RowLayout::build` (groups the processes that passed the filter, sorts groups by the sort column: PID uses the lowest member pid, Name and User the group label, RSS, Swap, Swap Δ and CPU the sums; lists members of expanded groups) and `summarize`. `AppState` keeps `swap_rates` (recomputed per snapshot, before the sort), `group_by` and `expanded_groups` (changed by their action handlers; the keys are cleared when the grouping changes), and `groups`, `visible_rows` and `summary`, rebuilt in `refresh_visible_rows`, never in render. `ProcessHistory` restarts when a pid comes back with another `start_time` (field 22 of `/proc/<pid>/stat`), so a reused pid does not inherit the old rates. `Enter` on a group row toggles it, `→`/`←` expand and collapse; `CycleProcessGrouping` returns a `Collect` with cgroups when it enters the cgroup mode. `process_swap_rate(pid)` and `top_swap_out(limit)` are the public rate API.
  - `boot.rs` — `BootStatus` (`Unknown`, `From`, `Lost`, `Untraced`, `NotListed`) of a device from `boot_origins` (`Action::UpdateBootOrigins(Option<_>)`: `None` clears what was known), and the `b` key: it opens `ConfirmDeviceOp` with `AddToFstab` or `RemoveFromFstab`, or says why it cannot. `Lost` is an active disk or file nothing lists; an active zram nothing explains is `Untraced`, never called lost.
  - `create_swap.rs` — swap file wizard modal handlers. `due_command(now)` (called by `main` on every frame tick) asks the bridge about the typed path once it has rested 250 ms; the answer is kept only for the path still typed. The fstab step is listed only when "On boot" is ticked and starts, through the returned `PlatformCommand`, once every creation step is done
  - `tuning.rs` — `TuningState` (last `TuningSnapshot`, selected row, `baseline` = each setting's value on the first reading, which `u` restores) and the Tuning tab handlers. Entering the tab (`SelectTab`, `NextTab`, `PrevTab`) returns `LoadTuning`. A submitted value is validated (`Tunable::parse`) and shown as applied right away (`TuningSnapshot::set_current`); the reload after every write corrects it if the kernel refused.
- **`actions.rs`** — `Action` enum (all state mutations, `SelectTab(Tab)`) + `DeviceOpKind`, `SortColumn` (data-free enums are `Copy`), `OpStatus` (carries `Error(String)`, so not `Copy`). `DeviceOpRequest { path, kind, priority }` is the one device-operation type: held by `Overlay::ConfirmDeviceOp`, carried by `Action::ExecuteDeviceOp` and `PlatformCommand::DeviceOp`. `Action::KillProcessResult { pid, result: Result<(), String> }`.
- **`input.rs`** — `resolve_key(KeyEvent, &KeyContext) -> Option<Action>`. Pure function, zero mutex locks, zero I/O (Tab on the path field emits `Action::RequestPathCompletions`, answered by the bridge via `platform::path_completions`). `KeyContext.device` carries `selected: Option<SelectedDevice { activity: SwapActivity, is_file }>`; `KeyContext.overlay: OverlayContext` mirrors `Overlay` and `resolve_key` matches it exhaustively: every overlay captures all keys, and only Ctrl+C escapes (except while a swap file is being created).
- **`create_swap.rs`** — wizard state types: `CreateSwapModal`, `CreateSwapField` (`is_text_input()`, `OnBoot` before `Submit`), `TargetHints` (debounce and the last `TargetInspection`), `PathCompletions` (items and highlighted index, with `step`/`clear`, held as `CreateSwapModal.completions`), `SizeUnit`, `CreateSwapStep`, `CreationOutcome::of(steps)` (`Running`, `Failed`, `Succeeded`: the one predicate `input.rs`, the reducer and the wizard footer use, so `Esc` never closes a running creation). UI state only — no I/O.
- **`shutdown.rs`** — cancels the shutdown token on SIGINT, SIGTERM or SIGHUP
- **`test_support.rs`** — `TempDir`, a per-test temporary directory removed on drop, even when an assertion panics
- **`tui.rs`** — terminal init, idempotent restore, `TerminalGuard` (restores on drop) and the panic hook
- **`ui/`** — `overview.rs`, `processes.rs`, `process_detail.rs`, `devices.rs`, `tuning.rs`, `create_swap.rs`, `statusbar.rs`, `design.rs`, `create_swap_hints.rs` (the wizard's hints: `wizard_hints`, `suggest_size`, pure and tested). `statusbar.rs` draws the footer for every tab: Processes and Devices expose `hints()` (Overview has none, and no tab hints show under a modal), the bar appends the global hints and the status and wraps greedily by width, so tab and global hints share one line when they fit; `statusbar::height` gives the layout the row count (1 to 2). When rows run out, tab hints go first, then global hints, so the status and `q quit` stay. Tabs draw no footer of their own. The Devices column header is `Table::header` inside the block. The Devices tab sizes the table to its rows and draws the details of the selected device below it (`detail_lines` returns one `Line` per fact, so a new source of facts appends lines; `details_area` hides the block under 3 rows of room and starts it on the table's bottom border). The In RAM, Ratio and Algo columns appear only when some device is compressed and the block is at least `min_table_width` wide (101). Read-only access to `&AppState`. `ui/mod.rs` draws the overlay with one exhaustive `match` (device and wizard modals on the content area, process detail on the frame). `render_tests` draws every tab with every overlay on a `TestBackend` at 120x40, 40x8 and 1x1, and checks the style of key cells. The process table builds only the rows in `scroll_window` (same scroll as a fresh `TableState`). `design.rs` holds every style, so no other `ui/` file builds a `Style::default()`: text roles (`dim`, `body`, `strong`, `accent`, `highlight`), status (`success`, `warning`, `warning_strong`, `danger`, `danger_strong`), chrome (`border_focus`, `tab_index`, `tab_selected`, `column_header`, `selected_row`, `table_highlight`, `key_hint`, `key_span`, `description_span`), chart series (`ram_series`, `swap_series`, `process_swap_series`, `overlap_series`), `colored(color)` and `exe_path(selected)` for render-time choices, the usage gauge (`usage_color`, `gauge_fill`, `gauge_label`), `format_bytes(u64)` for every size shown, `format_rate`/`rate` for the signed swap rate and its colour, and `centered_rect(area, ModalSize::{Percent, Fixed, WidthShare})`. Add a role helper there instead of a raw `Style::default().fg(...)` in a view. `ui/health.rs` draws the verdict (box or line), the PSI and swap activity boxes, the collapsed metrics line, the sparklines (the chart window squeezed into the available width, peak per bar, floor at the watch threshold) and the tab bar badge (`● pressure: ok|watch|high`, on the tab bar's top border so it shows on every tab); `ui/overview.rs` picks the density from the rows it gets (full, compact, minimal). `DeviceOpKind::command_label` (status bar) and `confirmation_label` (confirm modal) live in `actions.rs`.

## Editing /etc/fstab

Only `platform::fstab` decides the new content, only `linux/fstab_file.rs` writes it, and the tests give `LinuxBackend::with_fstab_path` a `TempDir`: never point a test at `/etc/fstab`. The preview the user confirms and the line written come from the same `swap_line`. See ADR 0003 for the safety rules.

## Tuning tab

- Settings are read by the bridge only on entering the tab and after each change, never per tick; every write is followed by a re-read (`TuningLoaded`), and errors go to the status bar through `SetError`.
- Root only for `Enter`, `s` and `u`: `input.rs` answers without root with the same `REQUIRES_ROOT` message as the Devices keys. zswap rows are read-only: they persist on the kernel command line, not in `sysctl.d`.
- `s` writes only `/etc/sysctl.d/90-swaptop.conf` (atomically) and warns when a later file wins at boot. Details in `docs/tuning.md` and `docs/adr/0002-tuning-saves-to-its-own-sysctl-d-file.md`.

## Before finishing a change

Run these and fix any issues:

```bash
rtk cargo build          # must compile clean (zero warnings)
rtk cargo clippy --all-targets -- -D warnings  # must pass with no warnings
rtk cargo fmt --check     # must be properly formatted
rtk cargo test           # all tests must pass
```

`Cargo.toml` has a `[lints.clippy]` section (`unwrap_used`, `expect_used`, `cast_possible_truncation`, `redundant_clone` as warnings, so errors under `-D warnings`); `main.rs` allows `unwrap`/`expect` in test builds only. Use `try_from`/`checked_*` instead of narrowing `as`, and `#[expect(lint, reason = "...")]` rather than a bare `#[allow]`.

CI (`.github/workflows/ci.yml`) also runs `cargo coverage`, the alias in `.cargo/config.toml` that holds the exclude regex and the 80% line floor: new logic outside `main.rs`, `tui.rs` and `ui/` needs tests. Deeper architecture notes: `docs/architecture.md`.

## Naming

Variables, parameters, closure arguments, pattern bindings, struct fields, enum variants and their fields, function and method names, and test helpers use descriptive, domain-oriented names. This applies to tests too.

- No single-letter names (`e`, `f`, `s`, `p`, `d`, `c`, `n`, `t`, `x`...) and no cryptic abbreviations (`snap`, `op`, `dev`, `cmd`, `col`, `sel`, `cur`, `idx`, `ctx`, `buf`, `ret`, `err`, `desc`, `prio`, `info`). Write `error`, `frame`, `snapshot`, `device_op`, `device`, `command`, `column`, `selected_index`, `key_context`, `header`, `return_code`, `priority`.
- The same list applies to fields and functions: `selected_device` not `selected_dev`, `sort_column` not `sort_col`, `error_message` not `error_msg`, `run_command` not `run_cmd`, `make_detail_key_context` not `make_detail_ctx`, `cpu_percent` not `cpu_pct`. A compound that ends in a banned word counts too (`status_info`, `swap_info`, `pending_op`). The one accepted compound is `device_op`, the domain term for a device operation (`DeviceOpRequest`, `handle_device_op`).
- Name by role, not by type: `|process| process.pid`, `Err(error) =>`, `.sort_by(|left, right| ...)`, `(sampled_at, bytes)`.
- Allowed exceptions: the `'a` lifetime, the `fd` (file descriptor) term and the `*_tx`/`*_rx` channel suffixes.
- When renaming with `sed`/`perl`, never apply word-boundary replacements to a whole file: `\bdev\b` rewrites the `"/dev/"` literal, and `\bn\b` or `\bt\b` match inside `\n`/`\t`. Scope the substitutions to line ranges or exact patterns, then compare the string literals before and after in the diff.

## Key constraints

- `platform_bridge.rs` owns the `PlatformProvider` — `main.rs` never imports platform backends directly
- PSI, `/proc/vmstat` and `MemAvailable` are read on every collect on the bridge thread, also while the Processes tab is hidden, because the verdict and the tab bar badge need them on every tab
- Per-process swap comes from `VmSwap` in `/proc/<pid>/status` (not smaps); runtime `/proc` reads run on the bridge thread, never during render (the one-time startup snapshot in `main` reads `/proc/swaps` before the bridge starts)
- The bridge skips process collection while the Processes tab is hidden (`PlatformCommand::Collect { include_processes: false }`), so `snapshot.processes` can be empty on purpose
- `/proc/<pid>/cgroup` is read only while the cgroup grouping is active (`include_cgroups`), so `ProcessRow::cgroup` is `None` otherwise; `oom_score` is read on every process collection (collections on the other tabs skip process reads entirely)
- `swapon`/`swapoff` require root — `main` reads `platform::running_as_root()` once into `AppState::is_root`, and `input.rs` refuses root-only keys with a message when it is false
- zram figures (`/sys/block/zramN/*`) and zswap figures (`/sys/module/zswap/parameters/*`, `/proc/meminfo`) are read on every collect, on the bridge thread: a few small files, readable without root. A missing file is `None`, shown as `-` or left out, never a collection error
- Inactive swap devices (`/dev` probes, `swap*` files) are rescanned at most every 15s, or right after a device op or a create-swap; `/proc/swaps` is read on every collect
- `/proc/swaps` is read as bytes: the kernel's octal escapes (`\040`, `\011`, `\012`, `\134`) are decoded and the path is built with `OsStr::from_bytes`, so paths with spaces or non-UTF-8 bytes reach `swapoff` and delete unchanged. Inactive-file discovery matches names on their lossy form but keeps the original path.
- `mkswap` receives `/proc/<swaptop pid>/fd/<fd>` of the still-open new file, never its name (`/proc/self` would name the child)
- History is in-memory only (no persistence between sessions) — RAM/swap `VecDeque`s capped at `max_history`; per-process history capped at `PROCESS_HISTORY_LEN` (900)
- Chart widget expects `Vec<(f64, f64)>` — convert `Instant` to seconds-since-start when feeding charts

## Visual E2E check (tmux)

`render_tests` cover layout with fixed data. For a UI change, also run the real binary against the live system in a detached tmux session and read the captured screen. This check is visual only: it never changes the system.

```bash
cargo build
tmux new-session -d -s swaptop-e2e -x 120 -y 40 target/debug/swaptop
sleep 2                                        # let a few 1s ticks fill the data
tmux capture-pane -t swaptop-e2e -p            # text, to check layout and content
tmux capture-pane -t swaptop-e2e -p -e         # with ANSI escapes, to check colours
tmux send-keys -t swaptop-e2e 2 && sleep 1     # then capture again, and so on
tmux resize-window -t swaptop-e2e -x 40 -y 8   # repeat the captures at small sizes
tmux kill-session -t swaptop-e2e
```

- **Never as root, never with keys that act on the system.** Run without `sudo`. Use only navigation and read-only keys: `1` `2` `3`, `Tab`, `j`/`k`, `s`, `/` and typing a filter, `Enter` on a process (detail), `Esc`. Never send `a`, `d`, `r`, `n` (device ops and the wizard) or `k` inside the process detail (kill). Without root the device keys only print a refusal, but do not rely on it.
- Capture each tab and each read-only overlay (filter, process detail) at 120x40, 80x24 and 40x8.
- Things to look for: text cut or overflowing a border, headers outside their block, empty areas, labels that disappear on a gauge fill, hints that wrap or leave a blank row, values that disagree with `free -b` or `swapon --show --bytes` taken at the same moment.
- Report what you saw with the captured lines as evidence. Glyph rendering and real contrast depend on the user's terminal, so say when a finding needs a look on their screen.
- Always `kill-session`, even when a step fails, so no stray swaptop keeps running.
