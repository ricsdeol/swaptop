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
| Type   | `Partition`, `File` or `Zram` |
| Total  | Swap capacity |
| Used   | Swap in use |
| %      | Usage percentage |
| Pri    | Kernel priority (higher is preferred) |
| Status | `ACTIVE`, `INACTIVE`, `⏳ Ns` while an operation runs, then `✓ OK` or `✗ ERROR` |

The column header is the first row inside the `Swap Devices` block, so it keeps
the same border as the list.

![Devices tab](screenshots/issue-20/devices-120x40.png)

## Footer hints

The tab hints (`a activate`, `d deactivate`, `r reset`, `n new swap`, `j/k navigate`)
and the global ones (`q quit`, `Tab next tab`, `1-3 switch tab`) share the status
bar. They sit on one line when they fit (120 columns) and wrap to the next line only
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
