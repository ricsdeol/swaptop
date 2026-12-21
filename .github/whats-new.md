## What's new since v0.1.0.alpha4

swaptop moves from "see your swap" to "understand it and fix it": it now tells you whether memory is under pressure and why, explains every number on screen, and can tune the kernel and make swap survive a reboot.

### Memory pressure at a glance
- **Overview verdict** in plain language (`ok`, `watch`, `high`) built from PSI (`/proc/pressure/memory`), swap-in/out rates and the time left before swap runs out, with sparklines and a pressure badge on every tab (#25).
- **Names the culprit**: under pressure the verdict points to the process with the biggest swap-out, even outside the Processes tab (#30).

### Processes
- **`Swap Δ` column**: how fast each process is swapping, in bytes per second (#24).
- **Grouping with `g`** by app, user or cgroup, with totals per group (#24).

### Devices, zram and zswap
- **Compressed swap details**: zram original size, real RAM cost, compression ratio and algorithm, plus zswap status (#23).
- **Overflow warning** when the top-priority device is full and swap spills to the next one (#23).
- **Persist on boot with `b`**: adds or removes the `/etc/fstab` line atomically, with a backup and a preview, and shows where each device comes from at boot (fstab, zram-generator, systemd unit) (#27).
- **Swap file wizard** suggests a size and checks the filesystem, free space and btrfs `nodatacow` before creating (#27).

### Tuning tab (`4`)
- View, explain, change and persist `vm.swappiness`, `vm.vfs_cache_pressure`, `vm.watermark_scale_factor`, `vm.page-cluster`, `vm.min_free_kbytes` and the zswap settings, saved to `/etc/sysctl.d/90-swaptop.conf` (#26).

### Help everywhere
- **`?`** opens the shortcuts and glossary of the current tab; **`i`** explains the selected process, device, panel or setting: what it is, how the numbers add up, whether the current value is a problem and what you can do (#28).

### Packaging
- Static musl binaries for **x86_64 and aarch64**, as `.deb`, `.rpm` and `.tar.gz`, tested on Debian 11 and Rocky Linux 8 (#31).

### Polish
- UI fixes (single chart legend, footers on one line, Devices header) and code-quality follow-ups (#21, #22).
