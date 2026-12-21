# swaptop

> A terminal swap and memory manager for Linux, inspired by `htop` and `btop`.

`swaptop` is a single-binary TUI to watch RAM and swap in real time, see which
processes are swapped out, and manage swap devices: activate, deactivate, reset,
delete and create swap files.

![swaptop overview](docs/screenshots/overview.png)

## Features

- A verdict on memory (`ok`, `watch`, `high`) from PSI, swap-in and how fast swap fills,
  with RAM and swap gauges and a 120-second history chart (see [docs/overview.md](docs/overview.md))
- Per-process table (RSS, swap, swap growth, CPU%) with sorting, filtering, grouping by
  app, user or cgroup, and a detail view with 15-minute history and `SIGTERM`
- Swap devices (active and inactive, zram with its compression ratio) with `swapon`,
  `swapoff`, reset, delete and the `/etc/fstab` line that brings each one back at boot
- Swap file wizard: exclusive `0600` create, allocate, `mkswap`, `swapon`, optional fstab entry
- Kernel memory settings (`vm.swappiness` and friends, zswap) with their boot source
- `?` help and `i` explanations of every panel, device, process and setting
- `swaptop report`: the same data as JSON Lines for AI agents and scripts

## Screenshots

| | |
|---|---|
| ![Processes grouped by app](docs/screenshots/processes-grouped.png) | ![Swap devices](docs/screenshots/devices.png) |
| Processes grouped by app | Swap devices and their boot origin |
| ![Kernel memory settings](docs/screenshots/tuning.png) | ![Explanation of the verdict](docs/screenshots/explain-verdict.png) |
| Kernel memory settings | `i` explains what a number means |

## Requirements

- Linux. Other platforms are stubs today (see [Platform support](#platform-support)).
- Rust 1.95 or newer (edition 2024)
- Root for anything that changes swap or signals another user's process

## Install and run

Each [release](https://github.com/ricsdeol/swaptop/releases) ships a `.deb`, an
`.rpm` and a `.tar.gz` for `x86_64` and `aarch64`. The binary is statically
linked against musl, so the same file runs on old and new distributions alike.

The quickest way is the install script. It picks the binary for your
architecture from the latest release, checks it against `SHA256SUMS.txt` and
installs it as `/usr/local/bin/swaptop` with mode `755`, asking for `sudo` only
when it needs to:

```bash
curl -fsSL https://raw.githubusercontent.com/ricsdeol/swaptop/main/install.sh | sh
```

Set `SWAPTOP_VERSION=v1.0.0` to pin a release or `SWAPTOP_INSTALL_DIR` to
install elsewhere, for example
`curl -fsSL https://raw.githubusercontent.com/ricsdeol/swaptop/main/install.sh | SWAPTOP_INSTALL_DIR="$HOME/.local/bin" sh`.

Or use your package manager with the files from the release page:

```bash
sudo apt install ./swaptop-<tag>-$(uname -m)-linux.deb   # Debian, Ubuntu
sudo dnf install ./swaptop-<tag>-$(uname -m)-linux.rpm   # Fedora, RHEL, Rocky
```

```bash
swaptop        # monitoring only
sudo swaptop   # unlocks device control and swap file creation
```

Or build from source:

```bash
git clone https://github.com/ricsdeol/swaptop
cd swaptop
cargo build --release
./target/release/swaptop        # monitoring only
sudo ./target/release/swaptop   # unlocks device control and swap file creation
```

## For AI agents and scripts

`swaptop report` prints the same data as the UI as JSON Lines, without a terminal:
read-only, no root needed, and it always exits on its own. Agents such as Claude
Code, Codex or Gemini CLI can learn it from `swaptop --help`.

```bash
swaptop report                              # one sample after ~5s
swaptop report --interval 5 --duration 60   # a sample every 5s for a minute, then a summary
```

Each line has a `type`: `meta` first (version, kernel, tuning settings), one `sample`
per interval (memory, verdict, PSI, swap rates, devices, zswap, top processes),
`error` for a failed collection and `summary` last. Details in [docs/report.md](docs/report.md).

![swaptop report piped to jq](docs/screenshots/report.png)

## Keys

| Key | Action |
|-----|--------|
| `1` `2` `3` `4` | Overview, Processes, Devices, Tuning |
| `Tab` / `Shift+Tab` | Next / previous tab |
| `?` | Help for the current tab: its keys and a short glossary (`j`/`k` scroll) |
| `i` | Explain what is selected: a process, a device, an Overview panel or a setting |
| `q` | Quit |
| `Ctrl+C` | Quit, from anywhere except while a swap file is being created |

While a modal is open (filter, confirmation, wizard, process detail) it owns the
keyboard: `Tab` and the digits do nothing until it closes, and `q` only closes the
process detail. In the filter and in the wizard text fields, `q`, `?`, `i` and the digits are
typed as text.

Tab-specific keys are in [Processes](docs/processes-screen.md) and
[Devices](docs/devices.md) and [Tuning](docs/tuning.md).

## Documentation

| Doc | What's in it |
|-----|--------------|
| [docs/processes-screen.md](docs/processes-screen.md) | Process table, sorting, filter, detail view and kill |
| [docs/devices.md](docs/devices.md) | Device table, swapon/swapoff/reset/delete, create swap wizard |
| [docs/help.md](docs/help.md) | The `?` help, the key table that feeds it and the `i` explanations |
| [docs/tuning.md](docs/tuning.md) | Kernel memory settings: current value, persisted source, range-checked edit, save to `sysctl.d` |
| [docs/report.md](docs/report.md) | `swaptop report`: JSON Lines output for agents and scripts |
| [docs/architecture.md](docs/architecture.md) | Layers, data flow, per-screen state and platform backends |
| [CLAUDE.md](CLAUDE.md) | Contributor rules: layer boundaries, naming, required checks |

## Development

```bash
cargo test                          # unit, property and render tests; no root needed
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo coverage                      # cargo-llvm-cov, 80% line floor (alias in .cargo/config.toml)
```

All four must pass before a commit; CI runs the same set.

## Platform support

| Feature | Linux | macOS | BSD | Windows |
|---------|-------|-------|-----|---------|
| RAM / swap totals | ✅ | 🔜 | 🔜 | 🔜 |
| Swap device list | ✅ | 🔜 | 🔜 | 🔜 |
| Per-process swap | ✅ | 🔜 | 🔜 | 🔜 |
| `swapon` / `swapoff` / create | ✅ | 🔜 | 🔜 | 🔜 |

On macOS swap is managed by `dynamic_pager`, so device control and swap file
creation will likely stay unavailable there.

## License

MIT, see [LICENSE](LICENSE).
