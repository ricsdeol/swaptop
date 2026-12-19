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
User keypress
  → input::resolve_key(KeyEvent, &KeyContext) → Option<Action>
  → main.rs dispatches Action to AppState::handle_action() [reducer, pure, no I/O]
  → for I/O actions (DeviceOp, CreateSwap): main.rs sends PlatformCommand to bridge
  → PlatformBridge (dedicated std::thread) calls PlatformProvider methods
  → bridge sends result Actions back via tokio::sync::mpsc → reducer updates state
  → ui/ reads &AppState on each frame (30fps) — render only, no mutations
```

### Layer rules

| Layer | May call | Must NOT call |
|-------|----------|---------------|
| `ui/` | read `&AppState` | mutate state, call platform, send commands |
| `input.rs` | return `Option<Action>` | lock mutex, do I/O, call platform |
| `app/` (reducer) | mutate `AppState` | do I/O, call platform, send commands |
| `main.rs` | lock state, send `PlatformCommand`, dispatch `Action` | call `PlatformProvider` directly |
| `platform_bridge.rs` | call `PlatformProvider`, send `Action` | read `AppState`, touch UI |
| `platform/` | system calls, `/proc`, `nix` | know about `Action`, `AppState`, UI |

### Modules

- **`main.rs`** — `tokio::select!` with 5 arms: shutdown, action_rx, tick (1s → `PlatformCommand::Collect`), frame_tick (30fps → draw), events (key → resolve → action). `AppState` as `Arc<Mutex<AppState>>`.
- **`platform_bridge.rs`** — owns `Box<dyn PlatformProvider>` on a `std::thread`. Receives `PlatformCommand` (Collect, DeviceOp, CreateSwap, KillProcess, Shutdown) via `std::sync::mpsc`. Sends `Action`s back via `tokio::sync::mpsc`. Emits `CollectStarted`/`CollectFinished` around collect.
- **`platform/mod.rs`** — `PlatformProvider` trait. Methods: `system_ram`, `system_swap`, `swap_devices`, `process_list`, `swap_on`, `swap_off`, `swap_reset`, `kill_process`, `capabilities`, `create_swap_file`. Returns data types only — no `Action`, no `AppState`.
- **`platform/types.rs`** — `SwapInfo`, `SwapDevice`, `ProcessRow`, `MemSnapshot`, `StepStatus`, `CreateSwapProgress`, `parse_swap_header`
- **`platform/swap_discovery.rs`** — finds inactive swap files by name pattern and checks the swap magic header
- **`platform/{bsd,macos,windows}.rs`** — stubs selected by `#[cfg(target_os)]`
- **`platform/factory.rs`** — `detect() -> Box<dyn PlatformProvider>` via `#[cfg(target_os)]`
- **`platform/linux/`** — `LinuxBackend` impl, `proc_reader.rs`, `create_swap.rs` (step runner)
- **`app/`** — `AppState` struct + `handle_action()` reducer (pure, no I/O). Split by domain:
  - `mod.rs` — struct, constructor, dispatcher, cross-cutting helpers
  - `snapshot.rs` — `UpdateSnapshot` orchestrator with domain callbacks
  - `devices.rs` — device navigation, operations, confirmations
  - `processes.rs` — table navigation, sorting, filtering
  - `create_swap.rs` — swap file wizard modal handlers
- **`actions.rs`** — `Action` enum (all state mutations) + `DeviceOpKind`, `OpStatus`, `SortColumn`
- **`input.rs`** — `resolve_key(KeyEvent, &KeyContext) -> Option<Action>`. Pure function, zero mutex locks.
- **`create_swap.rs`** — wizard state types: `CreateSwapModal`, `CreateSwapField`, `SizeUnit`, `CreateSwapStep`. UI state only — no I/O.
- **`tui.rs`** — terminal init/restore and the panic hook that restores the terminal
- **`ui/`** — `overview.rs`, `processes.rs`, `process_detail.rs`, `devices.rs`, `create_swap.rs`, `statusbar.rs`, `design.rs`. Read-only access to `&AppState`.

## Before finishing a change

Run these and fix any issues:

```bash
rtk cargo build          # must compile clean (zero warnings)
rtk cargo clippy -- -D warnings  # must pass with no warnings
rtk cargo fmt --check     # must be properly formatted
rtk cargo test           # all tests must pass
```

CI (`.github/workflows/ci.yml`) also runs `cargo llvm-cov` with a 70% line floor, excluding `main.rs`, `tui.rs` and `ui/`: new logic outside those needs tests. Deeper architecture notes: `docs/architecture.md`.

## Naming

Variables, parameters, closure arguments and pattern bindings use descriptive, domain-oriented names. This applies to tests too.

- No single-letter names (`e`, `f`, `s`, `p`, `d`, `c`, `n`, `t`, `x`...) and no cryptic abbreviations (`snap`, `op`, `dev`, `cmd`, `col`, `sel`, `cur`, `idx`, `ctx`, `buf`, `ret`, `err`, `desc`, `prio`, `info`). Write `error`, `frame`, `snapshot`, `device_op`, `device`, `command`, `column`, `selected_index`, `key_context`, `header`, `return_code`, `priority`.
- Name by role, not by type: `|process| process.pid`, `Err(error) =>`, `.sort_by(|left, right| ...)`, `(sampled_at, bytes)`.
- Allowed exceptions: the `'a` lifetime, the `fd` (file descriptor) term and the `*_tx`/`*_rx` channel suffixes.
- When renaming with `sed`/`perl`, never apply word-boundary replacements to a whole file: `\bdev\b` rewrites the `"/dev/"` literal, and `\bn\b` or `\bt\b` match inside `\n`/`\t`. Scope the substitutions to line ranges or exact patterns, then compare the string literals before and after in the diff.

## Key constraints

- `platform_bridge.rs` owns the `PlatformProvider` — `main.rs` never imports platform backends directly
- Per-process swap comes from `VmSwap` in `/proc/<pid>/status` (not smaps); all `/proc` reads run on the bridge thread, never during render
- The bridge skips process collection while the Processes tab is hidden (`processes_active: Arc<AtomicBool>`), so `snapshot.processes` can be empty on purpose
- `swapon`/`swapoff` require root — check `nix::unistd::geteuid() == 0` before calling
- History is in-memory only (no persistence between sessions) — RAM/swap `VecDeque`s capped at `max_history`; per-process history capped at `PROCESS_HISTORY_LEN` (900)
- Chart widget expects `Vec<(f64, f64)>` — convert `Instant` to seconds-since-start when feeding charts
