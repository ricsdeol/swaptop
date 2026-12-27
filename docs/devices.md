# Devices Tab

The Devices tab (`3`) lists active swap devices from `/proc/swaps` plus inactive
swap found on disk, and lets you activate, deactivate, reset, delete and create
swap. Inactive swap is discovered by reading the swap header of:

- files matching `swap*`, `*.swap` or `*.img` in `/`, and `swap*` or `*.swap` in `/var` and `/mnt`
- block devices in `/dev/`

The inactive scan is cached for 15 seconds and refreshed right after any device
operation or swap file creation.

## Requirements

Everything that changes swap needs root:

```bash
sudo swaptop
```

Without root the tab is read-only; the control keys show a "run with sudo" message.

## Columns

| Column | Description |
|--------|-------------|
| Path   | Device path (e.g. `/dev/sda2`, `/swapfile`) |
| Type   | `partition`, `file` or `zram` |
| Total  | Swap capacity |
| Used   | Swap in use |
| %      | Usage percentage |
| In RAM | zram only: RAM the device really occupies (`mem_used_total`, allocator overhead included) |
| Ratio  | zram only: stored size divided by In RAM, e.g. `3.7x` |
| Algo   | zram only: the compression algorithm in use, e.g. `zstd` |
| Pri    | Kernel priority (higher is preferred) |
| Status | `ACTIVE`, `INACTIVE`, `⏳ Ns` while an operation runs, then `✓ OK` or `✗ ERROR` |
| Boot   | What brings the device back after a reboot: `fstab ✓`, `zram-gen`, `systemd`, or `✗ lost` (see "Swap at boot") |

The three zram columns show `-` on other devices and on a zram whose sysfs files
cannot be read. They appear only when some device is compressed and the block is at
least 101 columns wide (the path keeps its 20 columns), so on 80 columns the path keeps its room and the same figures
are in the details below.

The Boot column needs the block to be at least 85 columns wide (111 with the zram
columns), so on 80 columns it gives way and the same fact is in the details below.

The column header is the first row inside the `Swap Devices` block, so it keeps
the same border as the list. The block is as tall as its rows, and the space under
it holds the details of the selected device.

![Devices tab](screenshots/devices.png)

## Details of the selected device

The block under the table is titled with the path of the selected device and follows
`j`/`k`. Each fact is its own line.

For any device that is full while others take its new pages (see "Overflow" below):

- `▲ Full. New swap goes to /dev/nvme0n1p1 (disk, slower).`

For a zram device:

- `Holds 5.6 GiB of pages in 1.5 GiB of RAM (3.7x with zstd), saving 4.1 GiB.`
- `Max size 6 GiB (disksize). Incompressible pages: 159.4 MiB.`

For any other device: its type, size and priority, how much is used and free (or
that it is inactive). On the device that takes the overflow it also says
`Takes the overflow from /dev/zram0.`

The capture at the top is a real machine read without root: the NVMe partition comes from
the `/dev/disk/by-uuid/...` line of `/etc/fstab`, and the details also show the zswap line.
At 80 columns the Boot column gives way and the details keep the fact.

A swap that is active but listed nowhere, which will not be there after a reboot,
gets a warning as the first lines of the block:

- `▲ Not in /etc/fstab: this swap will be off after the next reboot.`
- `Press b to add it.` (without root: `Run swaptop as root and press b to add it.`)

```
┌ Swap Devices ────────────────────────────────────────────────────────────────────────────────────────────────────────┐
│Path                                                    Type      Total     Used      %     Pri   Status     Boot     │
│/dev/zram0                                              zram      4 GiB     1 GiB     25%   100   ACTIVE     zram-gen │
│/dev/nvme0n1p1                                          partition 4 GiB     1 GiB     25%   -1    ACTIVE     fstab ✓  │
│/swap1                                                  file      4 GiB     1 GiB     25%   0     ACTIVE     ✗ lost   │
├ /swap1 ──────────────────────────────────────────────────────────────────────────────────────────────────────────────┤
│ ▲ Not in /etc/fstab: this swap will be off after the next reboot.                                                    │
│ Press b to add it.                                                                                                   │
│ file · 4 GiB · priority 0                                                                                            │
│ Using 1 GiB of 4 GiB, 3 GiB free.                                                                                    │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

A device that has a boot origin says so under its facts: `In /etc/fstab: <the line>`,
`Created at boot by zram-generator.` or `Started at boot by <unit>.`

When the zswap module exists, the block ends with its state, the same for every
device. With zswap off it is one line, `zswap: off · lzo · max pool 20% RAM`. With it
on it is a short block:

```
zswap: on · zstd · shrinker on · accept back at 90%
  Pool 43 MiB of 6 GiB max (0.7%).
  Holds 168 MiB of pages (3.9x), saving 125 MiB.
  Average: 1.2k pg/s stored, 40 pg/s from pool, 0 pg/s to disk.
  Since boot: pool limit hit 0 times, 0 pages rejected.
```

The last line needs root and debugfs. A figure the kernel does not give is left out.
Without the module nothing is shown.

On the Overview, with zswap on, the swap activity box names its rows `in from disk` and
`out to disk` (`pswpin` and `pswpout` count swap device IO only) and adds the pool's own
rate (`pool 1.2k`) when the box is wide enough. The verdict still reads the disk only.

The block needs at least 3 rows of room under the table and is cut to what fits
before that, so it never pushes the table. On 80x24 it is shown, on 40x8 the whole
content area is too short for it.

## Overflow

A device is full at 95% used or more. The kernel fills the highest priority first,
rotates between devices of equal priority and skips the full ones. So swaptop reports
an overflow when some active device at the highest priority is full: the others at
that priority take its share, and when the whole tier is full the best lower priority
tier does (every device tied there is listed). A full device with nowhere to go, or a
full lower priority device, is not reported. The Overview swap gauge puts `zram full`
right after `Swap` while a full device of the top priority is a zram. It sits before
the figures, so on a narrow terminal the percentage is cut first and the warning stays.

## Where the figures come from

All of it is readable without root, except the zswap debugfs counters, and a missing or unparsable file leaves the
figure out instead of failing the collection. The zram files are read on every
collect (a few small files per device).

| Figure | Source |
|--------|--------|
| Stored size and In RAM | `/sys/block/zramN/mm_stat`, fields 1 and 3 |
| Incompressible pages | `mm_stat` field 8 (`huge_pages`, when present) times the page size |
| Algorithm | `/sys/block/zramN/comp_algorithm`, the name in `[brackets]` |
| Max size | `/sys/block/zramN/disksize` |
| zswap on, compressor, pool limit, shrinker, accept threshold | `/sys/module/zswap/parameters/{enabled,compressor,max_pool_percent,shrinker_enabled,accept_threshold_percent}`; the limit in bytes is `max_pool_percent` of `MemTotal` |
| zswap pages stored, read and written back | `zswpout` and `zswpin` in `/proc/vmstat`, plus `zswpwb` for writeback (kernel 6.8+, not available on earlier ones); the block shows rates in pages per second (`pg/s`), averaged over the newest interval of at least 10s (longer after a collection gap), or over the seconds observed so far |
| zswap pool limit hits and rejected pages (root only) | `/sys/kernel/debug/zswap/{pool_limit_hit,reject_compress_poor,reject_alloc_fail,reject_reclaim_fail}` |
| zswap pool and what it holds | `Zswap:` and `Zswapped:` in `/proc/meminfo` (kernel 5.19+) |

The Used column and the stored size can differ: Used counts swap slots from
`/proc/swaps`, the stored size counts the data zram holds.

## Footer hints

The tab hints (`j/k navigate`, `a/d on/off`, `i explain`) and the closing ones
(`q quit`, `? help`) share the status bar; `r`, `b`, `n` and the other keys are in the help
(`?`, see [help.md](help.md)). They sit on one line when they fit (120 columns) and wrap to the next line only
when the width requires it, with no blank line between them.

## Keys

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `a` | Activate the selected inactive device (`swapon`, kernel-assigned priority) |
| `d` | Deactivate the selected device (`swapoff`); on a swap file opens the deactivate/delete modal |
| `r` | Reset an active device (`swapoff`, then `swapon` with the same priority) |
| `b` | Add the selected device to `/etc/fstab`, or remove its line (root only, with a confirmation that shows the diff) |
| `n` | Open the create swap wizard |

Every device operation (`a`, `d`, `r`, `b`) asks for confirmation first. The
confirmation is tied to the device shown in it, even if the list changes while
it is open. Creating a swap file has no separate confirmation: submitting a
valid form starts the job.

| Key in a confirmation | Action |
|-----------------------|--------|
| `c` / `Enter` | Confirm |
| `Esc` | Cancel |
| `Space` | In the swap file modal: toggle "also delete file" |
| `f` | In the swap file modal, when the file has an fstab line: toggle "also remove its line" |

Deleting only ever removes a regular file; symlinks, directories and devices are refused.

When the swap file has a line in `/etc/fstab`, the deactivate and delete modal also
offers to remove it (`[x] also remove its /etc/fstab line`, on by default, and applied
only when the file is deleted). A line left for a file that is gone makes the next boot
wait for it. The order is `swapoff`, the line, then the file: the line goes while the
path still resolves, and when it cannot be removed the file is kept and the message says
so. A failure at any step leaves the later ones undone.

## Reset

Reset runs `swapoff` followed by `swapon`, forcing every page in that device
back into RAM before re-enabling it. It needs enough free RAM to hold what is
currently swapped there; otherwise `swapoff` fails and the error shows in the
status bar.

## Create swap wizard

`n` opens a form with Path, Size, Unit (MiB/GiB), Priority (`-1` for the kernel
default, up to `32767`), "activate after creation" and "On boot".

| Key | Action |
|-----|--------|
| `↑` / `↓` | Move between fields |
| `Tab` on Path | Complete the path; repeat or `↓` to move through the matches |
| `Enter` on a match | Apply it |
| `Space` | Toggle the unit, the activate checkbox or "On boot" |
| `Enter` on Submit | Validate and start |
| `Esc` | Close the popup, or the wizard |

The steps run one by one with live status: target check, disk space, filesystem,
create and allocate, permissions, `mkswap`, `swapon` and, when "On boot" is ticked,
adding the file to `/etc/fstab`. The file is created
exclusively with mode `0600` and never through a symlink, and `mkswap` formats it
through swaptop's open descriptor (`/proc/<pid>/fd/<fd>`), so renaming the path
to a symlink meanwhile cannot redirect it. A failure while allocating, setting
permissions or running `mkswap` removes the file created by this run; a `swapon`
failure leaves the finished swap file in place, ready to activate later. If the
path already holds a swap file, the wizard offers to activate it instead of
overwriting, even when the disk has no room for a new file of that size.

While the steps run, `Esc` and `Ctrl+C` do nothing; once every step is done `Esc`
closes the wizard, after a failed step it returns to the form, and in both cases
`Ctrl+C` quits again. If the job thread dies without reporting, the step it was on
is marked failed so the wizard does not stay stuck.

A SIGINT, SIGTERM or SIGHUP cancels the job. Cancellation is checked between
steps and between zero-fill blocks, not inside a syscall, so an operation already
running (`mkswap` or `swapon` included) may still finish. Cancellation seen before
`mkswap` starts removes the file this run created; seen after `mkswap`, it keeps
the finished swap file and skips `swapon`. swaptop waits at most 2 seconds for that
cleanup; a job still running after that is left behind when swaptop exits, and its
partial file may stay on disk.

### Hints in the form

```
┌ New Swap File ───────────────────────────────────────────────────────────────┐
│Path:     [/swap1                        ]        ext4 · 112 GiB free         │
│Size:     [2                             ]  GiB   suggested: 4 GiB            │
│Priority: [0                             ]        zram0 uses 100, swap1 uses..│
│Activate: [x] activate after create                                           │
│On boot:  [x] add to /etc/fstab                                               │
│  + /swap1  none  swap  defaults,pri=0  0  0                                  │
│                                                                              │
│                                                                              │
│                                                                              │
│   [  Create  ]                                                               │
│                                                                              │
│  ↑/↓ navigate · Space toggle · Enter submit · Esc cancel                     │
└──────────────────────────────────────────────────────────────────────────────┘
```

The form answers three questions while you type, to the right of the fields:

| Field | Hint | Source |
|-------|------|--------|
| Path | `ext4 · 112 GiB free`, or `directory not found`, `already swap: Create activates it`, `exists and is not swap` | The backend, asked about the path 250 ms after the last keystroke (`PlatformCommand::InspectSwapTarget`): `/proc/mounts` for the filesystem, `statvfs` for the free space of the directory, the swap header for what is already there |
| Size | `suggested: 4 GiB`, or `does not fit: 3 GiB free` | The RAM size, whether a zram is active, and the free space (rules below) |
| Priority | `zram0 uses 100, nvme0n1p1 uses -1`, or `outranks zram0 (100): disk first` | The active devices; the warning shows when the typed priority is at or above an active zram's |

The suggestion, in whole GiB, is a starting point and not a measurement:

- with an active zram: a quarter of the RAM, at least 1 GiB and at most 4 GiB (only the overflow needs room);
- without zram, RAM up to 2 GiB: twice the RAM; up to 8 GiB: the RAM; above that, a quarter of it between 8 and 16 GiB (hibernation needs the whole RAM);
- then cut to what fits in the free space with the 10% margin. When no whole GiB fits the hint says so.

While the Size field is focused, the reason of the suggestion is written under the
fields (`RAM 30 GiB, zram present: 4 GiB is enough for overflow`).

A size that does not fit (the size plus the 10% margin the backend demands) is refused
on submit with `not enough space: need 11 GiB (incl. 10% margin), have 10 GiB`, before
anything is created. It is not refused when the path already holds a swap file, which
is only activated and needs no room. Without an answer for exactly the typed path the
form does not refuse and the backend still checks while it runs.

On btrfs the form reads the `nodatacow` attribute of the directory. A copy-on-write
directory is refused on submit (`btrfs directory is copy-on-write: run chattr +C on it
first`) and flagged in the form, because `swapon` would reject the file only after the
whole file was written. swaptop never runs `chattr +C` itself (see
[ADR 0001](adr/0001-btrfs-swap-files-are-zero-filled.md)), so the issue's wording
"created with nodatacow" is a refusal plus the instruction instead. When the attribute
cannot be read the form warns and does not refuse.

"On boot" shows the line it would add when no matching fstab entry exists, for example
`+ /swap1  none  swap  defaults,pri=0  0  0`. The preview is shown only for a path and a
priority the wizard accepts. The line is written after the swap file is created, whether
or not "activate after creation" is ticked, and also when the wizard only activates a
swap file that was already there. A file that already has a line, written in any form, is
left unchanged and counts as done.

## Swap at boot

The Boot column and the details come from three places, read without root. The first
match wins. Facts used for the rules below: systemd.swap(5) for `noauto`, systemd.unit(5)
for the unit load path and masking, zram-generator.conf(5) for the configuration paths.

| Origin | How it is found |
|--------|-----------------|
| `fstab ✓` | A swap line of `/etc/fstab` without `noauto` (systemd.swap(5): such a line is not brought up at boot) whose spec leads to the device: the path itself, a symlink to it (`/dev/disk/by-uuid/...`), or `UUID=`, `LABEL=`, `PARTUUID=`, `PARTLABEL=` resolved through `/dev/disk/by-*`. Read on every collection |
| `zram-gen` | A zram device named by a `[zramN]` section of `zram-generator.conf` (zram-generator.conf(5): `/etc/systemd`, `/run/systemd`, `/usr/local/lib/systemd` or `/usr/lib/systemd`, the first main file found plus the `.conf.d` drop-ins, where a file name in a higher directory hides the same name below it, so a symlink to `/dev/null` turns a vendor drop-in off), when the generator binary is installed |
| `systemd` | An enabled `.swap` unit whose `What=` is the device, searched in the load path of systemd.unit(5): `/etc/systemd/system`, `/run/systemd/system`, `/usr/local/lib/systemd/system`, `/usr/lib/systemd/system` (and `/lib`). The first directory with a unit of that name wins, and an empty unit or a symlink to `/dev/null` is a mask that hides the ones below it |
| `✗ lost` | An active disk partition or swap file none of the above brings back |
| `?` | An active zram none of the above explains. Distributions have their own ways to create one, so swaptop does not claim it will be lost: the details say `Not in /etc/fstab or the zram-generator configuration: swaptop cannot tell how this zram starts at boot.` |

The units under `/run/systemd/generator` are not counted: they are made from fstab and
from zram-generator, which are read directly. The unit and generator scan is cached for
15 seconds; fstab is read every second, so editing it by hand shows up at once.

`b` only touches `/etc/fstab`. On a device that comes from zram-generator or a unit it
says so and does nothing, and on a zram nothing lists it refuses, because swaptop cannot
tell how a zram starts at boot and a zram line in fstab would not recreate the device.

### Safety rules of the fstab edit

The full reasoning is in [ADR 0003](adr/0003-editar-o-fstab-uma-linha-por-vez.md).

- Needs root, like every device operation.
- One line is added at the end or one line is cut. Comments, order and every other byte stay as they were, including a missing final newline.
- A line is cut only when it names the device exactly. It refuses, with a message, when two lines match, when the device already has a line written differently (instead of adding a duplicate), and when the path has control characters.
- The first change of a session saves the file as `/etc/fstab.swaptop.bak`; the confirmation says so.
- The write is atomic: a temporary file in `/etc` created exclusively, with the owner and mode of the original, synced and renamed over `/etc/fstab`, and the directory synced. A symlinked `/etc/fstab` is refused.
- The file is read again right before the edit, so the confirmed diff is checked against what is there now.
- A new line names the device by its path (partitions included) and carries `pri=` only for priorities from 0 up.

The confirmation shows the exact change:

```
┌ Persist on boot ─────────────────────────────────────────────────────────────────────────────┐
│                                                                                              │
│  Persist /swap1 on boot                                                                      │
│  /etc/fstab                                                                                  │
│  + /swap1  none  swap  defaults,pri=0  0  0                                                  │
│                                                                                              │
│  A backup is saved as /etc/fstab.swaptop.bak                                                 │
│                                                                                              │
│   c  confirm     Esc  cancel                                                                 │
│                                                                                              │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

## Platform notes

Only Linux is supported today. On macOS swap is managed by `dynamic_pager`, so
device control is not expected to be available there.
