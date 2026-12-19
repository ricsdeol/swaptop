# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
rtk cargo build                   # build debug
rtk cargo build --release         # build release
rtk cargo run                     # run (requires Linux for full functionality)
rtk cargo test                    # run all tests
rtk cargo test <test_name>        # run a single test
rtk cargo clippy -- -D warnings   # lint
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
  → ui/ reads &AppState on each frame (30fps) — render only, no mutations
```

### Layer rules

| Layer | May call | Must NOT call |
|-------|----------|---------------|
| `ui/` | read `&AppState` | mutate state, call platform, send commands |
| `input.rs` | return `Option<Action>` | lock mutex, do I/O, call platform |
| `app/` (reducer) | mutate `AppState`, return `Option<PlatformCommand>` | do I/O, call platform, send commands |
| `main.rs` | own `AppState`, dispatch `Action`, forward the returned `PlatformCommand` | decide effects, call `PlatformProvider` directly |
| `platform_bridge.rs` | call `PlatformProvider`, send `Action` | read `AppState`, touch UI |
| `platform/` | system calls, `/proc`, `nix` | know about `Action`, `AppState`, UI |

### Modules

- **`main.rs`** — `run` owns the `AppState` (no mutex). `tokio::select!` with 5 arms turns each source into one `Action`: shutdown, action_rx, tick (1s → `bridge.ensure_running()?`, then `Action::Tick`), frame_tick (30fps → draw), events (key → resolve). The action goes to `handle_action`, and the returned `PlatformCommand`, if any, goes to the bridge.
- **`commands.rs`** — `PlatformCommand` (`Collect { include_processes }`, `DeviceOp`, `CreateSwap(CreateSwapRequest)`, `KillProcess`, `ListPathCompletions`, `Shutdown`): plain data the reducer returns and the bridge runs. `Tick` yields `Collect` only when no collection is pending, with `include_processes` true on the Processes tab.
- **`platform_bridge.rs`** — owns `Box<dyn PlatformProvider>` on a `std::thread`. Receives `PlatformCommand` via `std::sync::mpsc`. Sends `Action`s back via `tokio::sync::mpsc`. Emits `CollectStarted`/`CollectFinished` around collect. `send` returns `Err(BridgeClosed)` once the thread is gone, and `main` then exits with an error. Each create-swap runs on its own thread from the backend's `prepare_create_swap` job.
- **`platform/error.rs`** — `PlatformError` (`thiserror`): io, `Swapon`/`Swapoff`/`Kill` with the syscall error, `SignalRefused`, `InsufficientSpace { required, available }`, `Mkswap(CommandError)`, target checks, `Unsupported`. `platform::Result<T>` uses it. The bridge and the create-swap step runner turn it into text only where the UI shows a message (`OpStatus::Error`, `StepStatus::Error`, `SetError`); `color_eyre` lives only in `main.rs`.
- **`platform/mod.rs`** — `running_as_root()` (`geteuid` behind `cfg(unix)`, read once by `main`) and the `PlatformProvider` trait. Methods: `system_ram`, `system_swap`, `swap_devices`, `process_list`, `swap_on(path, priority)`, `swap_off`, `swap_reset(path, priority)`, `kill_process` (refuses pid 0, 1, swaptop itself and pids beyond `i32`), `capabilities`, `invalidate_device_cache`, `prepare_create_swap(CreateSwapRequest)`. Returns data types only — no `Action`, no `AppState`.
- **`platform/types.rs`** — `SwapInfo`, `SwapDevice`, `ProcessRow`, `MemSnapshot`, `StepStatus`, `StepId` (wizard steps, `ALL` + `label()`), `SwapPriority` (-1..=32767, user input only; kernel-assigned priorities like -2 stay `i16`), `CreateSwapRequest` + `CreateSwapPlan { Full { activate_after }, ActivateOnly }` (validated by the reducer), `CreateSwapProgress`
- **`platform/swap_discovery.rs`** — `is_swap_header(&[u8])` and `has_swap_magic(&mut File)` (the one header probe used by file discovery, `/dev` probing and the create-swap target check), plus inactive swap-file discovery by name pattern
- **`platform/{bsd,macos,windows}.rs`** — stubs selected by `#[cfg(target_os)]`. `platform/linux/` and `swap_discovery` compile only on Linux, `nix` is a `cfg(unix)` dependency and `shutdown.rs` falls back to `ctrl_c` off Unix. Only the Linux target is checked locally.
- **`platform/factory.rs`** — `detect() -> Box<dyn PlatformProvider>` via `#[cfg(target_os)]`
- **`platform/linux/`** — `LinuxBackend` impl, `proc_reader.rs`, `create_swap.rs` (step runner)
- **`app/`** — `AppState` struct + `handle_action()` reducer (pure, no I/O). `AppState::new(capabilities, is_root)` takes root status from `main`. Split by domain:
  - `mod.rs` — struct, constructor, dispatcher, `Overlay`, `RunningDeviceOp { op, started }`, cross-cutting helpers
  - `Overlay` holds the one modal or exclusive mode that owns the keyboard: `None`, `Filter`, `ConfirmDeviceOp(PendingDeviceOp)`, `ConfirmOffDelete`, `CreateSwap(Box<CreateSwapModal>)`, `ProcessDetail { pid, confirm_kill }`. `open_overlay` is a no-op while another is open (first wins); `close_overlay_if` closes only the matching variant. `filter_text` stays outside, so the filter survives leaving the filter mode.
  - `snapshot.rs` — `UpdateSnapshot` orchestrator with domain callbacks
  - `devices.rs` — device navigation, operations, confirmations
  - `processes.rs` — table navigation, sorting, filtering
  - `create_swap.rs` — swap file wizard modal handlers
- **`actions.rs`** — `Action` enum (all state mutations, `SelectTab(Tab)`) + `DeviceOpKind`, `OpStatus`, `SortColumn` (data-free enums are `Copy`)
- **`input.rs`** — `resolve_key(KeyEvent, &KeyContext) -> Option<Action>`. Pure function, zero mutex locks, zero I/O (Tab on the path field emits `Action::RequestPathCompletions`, answered by the bridge via `platform::path_completions`). `KeyContext.overlay: OverlayContext` mirrors `Overlay` and `resolve_key` matches it exhaustively: every overlay captures all keys, and only Ctrl+C escapes (except while a swap file is being created).
- **`create_swap.rs`** — wizard state types: `CreateSwapModal`, `CreateSwapField`, `SizeUnit`, `CreateSwapStep`. UI state only — no I/O.
- **`shutdown.rs`** — cancels the shutdown token on SIGINT, SIGTERM or SIGHUP
- **`tui.rs`** — terminal init, idempotent restore, `TerminalGuard` (restores on drop) and the panic hook
- **`ui/`** — `overview.rs`, `processes.rs`, `process_detail.rs`, `devices.rs`, `create_swap.rs`, `statusbar.rs`, `design.rs`. Read-only access to `&AppState`. `ui/mod.rs` draws the overlay with one exhaustive `match` (device and wizard modals on the content area, process detail on the frame). `render_tests` draws every tab with every overlay on a `TestBackend` at 120x40, 40x8 and 1x1.

## Before finishing a change

Run these and fix any issues:

```bash
rtk cargo build          # must compile clean (zero warnings)
rtk cargo clippy --all-targets -- -D warnings  # must pass with no warnings
rtk cargo fmt --check     # must be properly formatted
rtk cargo test           # all tests must pass
```

`Cargo.toml` has a `[lints.clippy]` section (`unwrap_used`, `expect_used`, `cast_possible_truncation`, `redundant_clone` as warnings, so errors under `-D warnings`); `main.rs` allows `unwrap`/`expect` in test builds only. Use `try_from`/`checked_*` instead of narrowing `as`, and `#[expect(lint, reason = "...")]` rather than a bare `#[allow]`.

CI (`.github/workflows/ci.yml`) also runs `cargo llvm-cov --ignore-filename-regex '/src/(main|tui)\.rs$|/src/ui/' --fail-under-lines 80`: new logic outside `main.rs`, `tui.rs` and `ui/` needs tests. Deeper architecture notes: `docs/architecture.md`.

## Naming

Variables, parameters, closure arguments and pattern bindings use descriptive, domain-oriented names. This applies to tests too.

- No single-letter names (`e`, `f`, `s`, `p`, `d`, `c`, `n`, `t`, `x`...) and no cryptic abbreviations (`snap`, `op`, `dev`, `cmd`, `col`, `sel`, `cur`, `idx`, `ctx`, `buf`, `ret`, `err`, `desc`, `prio`, `info`). Write `error`, `frame`, `snapshot`, `device_op`, `device`, `command`, `column`, `selected_index`, `key_context`, `header`, `return_code`, `priority`.
- Name by role, not by type: `|process| process.pid`, `Err(error) =>`, `.sort_by(|left, right| ...)`, `(sampled_at, bytes)`.
- Allowed exceptions: the `'a` lifetime, the `fd` (file descriptor) term and the `*_tx`/`*_rx` channel suffixes.
- When renaming with `sed`/`perl`, never apply word-boundary replacements to a whole file: `\bdev\b` rewrites the `"/dev/"` literal, and `\bn\b` or `\bt\b` match inside `\n`/`\t`. Scope the substitutions to line ranges or exact patterns, then compare the string literals before and after in the diff.

## Key constraints

- `platform_bridge.rs` owns the `PlatformProvider` — `main.rs` never imports platform backends directly
- Per-process swap comes from `VmSwap` in `/proc/<pid>/status` (not smaps); all `/proc` reads run on the bridge thread, never during render
- The bridge skips process collection while the Processes tab is hidden (`PlatformCommand::Collect { include_processes: false }`), so `snapshot.processes` can be empty on purpose
- `swapon`/`swapoff` require root — `main` reads `platform::running_as_root()` once into `AppState::is_root`, and `input.rs` refuses root-only keys with a message when it is false
- Inactive swap devices (`/dev` probes, `swap*` files) are rescanned at most every 15s, or right after a device op or a create-swap; `/proc/swaps` is read on every collect
- History is in-memory only (no persistence between sessions) — RAM/swap `VecDeque`s capped at `max_history`; per-process history capped at `PROCESS_HISTORY_LEN` (900)
- Chart widget expects `Vec<(f64, f64)>` — convert `Instant` to seconds-since-start when feeding charts
