## What's new since v1.0.0

This release is about acting on what you see: swaptop now classifies your swap setup and says what to change, shows what zswap is actually doing, and gives scripts and AI agents the same numbers through `swaptop report`.

### Tuning
- **Swap setup advice**: the Tuning tab (`4`) names your setup (no swap, disk only, zram, zram + disk and so on) and, when something is worth changing, says what, with the evidence, the cost and the source. Suggested values show next to the setting, `Enter` opens the editor prefilled and `i` explains the advice. Nothing is applied on its own (#36).

### zswap
- **Activity and writeback**: Devices shows a zswap block with pool use against its limit, compression ratio, RAM saved and the rates of pages stored, read back and written to disk. Overview separates disk traffic from pool traffic, and Tuning lists `zswap.shrinker_enabled` and `zswap.accept_threshold_percent`, both read-only (#35).

### Overview
- **Clearer pressure box**: the PSI rows read `some task` and `all tasks`, each with its level, and the title says the percentages are time spent waiting for memory (#37).

### For scripts and AI agents
- **`swaptop report`**: a read-only JSON Lines mode that needs no terminal and no root, and always exits on its own. It prints the settings, periodic samples (verdict, PSI, swap rates, devices, zswap, top processes) and a closing summary. Options are `--interval`, `--duration` and `--top`, and `swaptop --help` documents every field (#32, 6cb1431).

### Packaging
- **Install script**: `install.sh` picks the binary for your architecture, verifies the checksum and installs it (7ed9641).
