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

The three zram columns show `-` on other devices and on a zram whose sysfs files
cannot be read. They appear only when some device is compressed and the block is at
least 101 columns wide (the path keeps its 20 columns), so on 80 columns the path keeps its room and the same figures
are in the details below.

The column header is the first row inside the `Swap Devices` block, so it keeps
the same border as the list. The block is as tall as its rows, and the space under
it holds the details of the selected device.

![Devices tab](screenshots/issue-15/devices-zram-120x40.png)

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

![Partition selected](screenshots/issue-15/devices-partition-120x40.png)

When the zswap module exists, the last line of the block is its state, for every
device: `zswap: on · compressor lz4 · pool 412 MiB of max 20% RAM · holds 1.3 GiB`.
When it is off only the compressor and the pool limit are shown. Without the module
the line is absent.

The block needs at least 3 rows of room under the table and is cut to what fits
before that, so it never pushes the table. On 80x24 it is shown, on 40x8 the whole
content area is too short for it.

![Devices at 80x24](screenshots/issue-15/devices-zram-80x24.png)

![Devices at 40x8](screenshots/issue-15/devices-zram-40x8.png)

## Overflow

A device is full at 95% used or more. The kernel fills the highest priority first,
rotates between devices of equal priority and skips the full ones. So swaptop reports
an overflow when some active device at the highest priority is full: the others at
that priority take its share, and when the whole tier is full the best lower priority
tier does (every device tied there is listed). A full device with nowhere to go, or a
full lower priority device, is not reported. The Overview swap gauge puts `zram full`
right after `Swap` while a full device of the top priority is a zram. It sits before
the figures, so on a narrow terminal the percentage is cut first and the warning stays:

![Overview swap gauge](screenshots/issue-15/overview-120x40.png)

## Where the figures come from

All of it is readable without root, and a missing or unparsable file leaves the
figure out instead of failing the collection. The zram files are read on every
collect (a few small files per device).

| Figure | Source |
|--------|--------|
| Stored size and In RAM | `/sys/block/zramN/mm_stat`, fields 1 and 3 |
| Incompressible pages | `mm_stat` field 8 (`huge_pages`, when present) times the page size |
| Algorithm | `/sys/block/zramN/comp_algorithm`, the name in `[brackets]` |
| Max size | `/sys/block/zramN/disksize` |
| zswap on, compressor, pool limit | `/sys/module/zswap/parameters/{enabled,compressor,max_pool_percent}` |
| zswap pool and what it holds | `Zswap:` and `Zswapped:` in `/proc/meminfo` (kernel 5.19+) |

The Used column and the stored size can differ: Used counts swap slots from
`/proc/swaps`, the stored size counts the data zram holds.

## Footer hints

The tab hints (`j/k navigate`, `a/d on/off`, `i explain`) and the closing ones
(`q quit`, `? help`) share the status bar; `r`, `n` and the other keys are in the help
(`?`, see [help.md](help.md)). They sit on one line when they fit (120 columns) and wrap to the next line only
when the width requires it, with no blank line between them.

![Devices tab at 40x8](screenshots/issue-20/devices-40x8.png)

## Keys

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `a` | Activate the selected inactive device (`swapon`, kernel-assigned priority) |
| `d` | Deactivate the selected device (`swapoff`); on a swap file opens the deactivate/delete modal |
| `r` | Reset an active device (`swapoff`, then `swapon` with the same priority) |
| `n` | Open the create swap wizard |

Every device operation (`a`, `d`, `r`) asks for confirmation first. The
confirmation is tied to the device shown in it, even if the list changes while
it is open. Creating a swap file has no separate confirmation: submitting a
valid form starts the job.

| Key in a confirmation | Action |
|-----------------------|--------|
| `c` / `Enter` | Confirm |
| `Esc` | Cancel |
| `Space` | In the swap file modal: toggle "also delete file" |

Deleting only ever removes a regular file; symlinks, directories and devices are refused.

## Reset

Reset runs `swapoff` followed by `swapon`, forcing every page in that device
back into RAM before re-enabling it. It needs enough free RAM to hold what is
currently swapped there; otherwise `swapoff` fails and the error shows in the
status bar.

## Create swap wizard

`n` opens a form with Path, Size, Unit (MiB/GiB), Priority (`-1` for the kernel
default, up to `32767`) and "activate after creation".

| Key | Action |
|-----|--------|
| `↑` / `↓` | Move between fields |
| `Tab` on Path | Complete the path; repeat or `↓` to move through the matches |
| `Enter` on a match | Apply it |
| `Space` | Toggle the unit or the activate checkbox |
| `Enter` on Submit | Validate and start |
| `Esc` | Close the popup, or the wizard |

The steps run one by one with live status: target check, disk space, filesystem,
create and allocate, permissions, `mkswap`, `swapon`. The file is created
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

## Platform notes

Only Linux is supported today. On macOS swap is managed by `dynamic_pager`, so
device control is not expected to be available there.
