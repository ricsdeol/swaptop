# Processes Tab

The Processes tab (`2`) lists user-space processes with memory and CPU usage.
Kernel threads are hidden. Process data is collected while this tab is
open, once per second, and on the other tabs only while the verdict is watch or high (so the
Overview can name the process with the biggest swap-out; see [overview.md](overview.md)).

## Columns

| Column | Description |
|--------|-------------|
| PID    | Process ID |
| Name   | Command name in bold, then the executable path dimmed and cut in the middle (`~/.local/…/steamrt64/steam`) so the binary stays readable. `/home/<user>/` shows as `~/` |
| User   | Owner |
| RSS    | Resident memory (RAM) |
| Swap   | Swapped-out memory, from `VmSwap` in `/proc/PID/status` |
| Swap Δ | How fast `VmSwap` is changing, in bytes per second: `+` is going to swap, `-` is coming back to RAM, `-` alone means there are no two recent samples yet |
| CPU%   | CPU usage since the previous sample |

The sort column is marked `▾`. Narrow terminals drop columns in this order: User, PID,
CPU%, RSS, Procs. Name, Swap and Swap Δ always stay.

![Processes tab](screenshots/issue-16/processes-ungrouped-120x40.png)

### Swap Δ

The rate comes from the two latest samples of the per-process swap history (the one the
detail charts use), by a pure function (`app::process_groups::swap_rate`). It is
`None`, shown as `-`, for a process seen once, and also when the two samples are more
than 5 seconds apart, which is what happens right after coming back from another tab
(process data is not collected while the tab is hidden, unless the verdict is watch or
high). Positive rates are yellow,
negative ones green. Sorting by Swap Δ puts the fastest swap-out first and always leaves
the processes without a rate at the end.

`AppState::process_swap_rate(pid)` and `AppState::top_swap_out(limit)` expose the rates
to the rest of the app. The footer uses the second one for `swapping out:`.

## Grouping

`g` cycles **none → app → user → cgroup → none**. A group row sums RSS, swap, Swap Δ and
CPU% of its members and counts them in `Procs`.

| Mode | Group key |
|------|-----------|
| app | The command name (`comm`) |
| user | The owner of the process |
| cgroup | The path in `/proc/<pid>/cgroup` (the unified `0::` line, or the `name=systemd` one on v1/hybrid hosts), shown by its last component: the systemd unit or the container |

`Enter` toggles the group under the cursor, `→` expands it and `←` collapses it. With no grouping,
or on a member row, `Enter` opens the process detail. Expanded groups stay expanded
across refreshes (they are remembered by key) and are forgotten when the grouping
changes. Groups are sorted by the sort column: PID uses the lowest PID of the group, Name
and User use the group label, and RSS, Swap, Swap Δ and CPU% use the sums. Members
keep the order of the process sort. A pid that comes back as a different process (its
start time changed) starts a fresh swap history instead of inheriting the old rate.

The filter keeps the groups that have at least one matching member, and a group shows
the sums of the matching members only.

![Grouped by app, one group expanded](screenshots/issue-16/grouped-app-expanded-120x40.png)

![Grouped by cgroup](screenshots/issue-16/grouped-cgroup-120x40.png)

The cgroup of each process is read in the bridge thread, one `/proc/<pid>/cgroup` read
per process, and **only while the cgroup grouping is showing** (`Collect` carries
`include_cgroups`, like `include_processes` for the tab). Entering the mode asks for a
collection right away. Until it arrives, processes sit in an `(unknown)` group.

Not done: the group row does not show the cgroup's own `memory.swap.current` and
`memory.max` yet. It needs the full cgroup path to travel to a per-group read in the
bridge, which is a follow-up.

## Footer

Inside the block, under a rule, a summary line: `685 processes · total swap 21.4 GiB ·
swapping out: gnome-shell, chrome`. In a grouping it reads `684 processes in 198 groups
· ...`. The count and the swap total cover the rows that pass the filter; `swapping out`
names (up to three) the processes with the fastest growing swap on the whole system.
It is left out when nothing is growing. The summary hides when the block is too short
to also show rows.

## Footer hints

`j/k navigate  Enter details  i explain` share one line with the closing hints
(`q quit  ? help`) when the width allows it, and wrap only when it does not. In a
grouping `Enter` reads `expand/details`. The other keys (`s`, `g`, `/`, `Tab`, the tab
digits) are in the help (`?`, see [help.md](help.md)). While the filter is open the
footer becomes `Enter/Esc exit filter` and `Backspace delete char`, because `q` and `?`
are typed there.

![Processes tab at 80x24](screenshots/issue-16/grouped-app-80x24.png)

![Narrow, 40 columns](screenshots/issue-16/grouped-app-40x14.png)

At 40x8 the content area of every tab is empty because the tab bar, the gaps and the
status bar take all the rows.

## Keys

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `s` | Cycle the sort column, always descending (Swap → Swap Δ → CPU% → PID → Name → User → RSS → Swap) |
| `g` | Cycle the grouping (none → app → user → cgroup) |
| `→` | Expand the selected group |
| `←` | Collapse the selected group |
| `/` | Open the filter |
| `Enter` | Expand or collapse a group row; open the detail view of a process row |

## Filter

`/` opens the filter bar. Typing narrows the list to processes whose name or
executable path contains the text, ignoring case. `Enter` or `Esc` closes the
bar and keeps the filter, shown at the right of the block title; open it again and use
`Backspace` to change or clear it.

![Grouped and filtered](screenshots/issue-16/grouped-app-filter-120x40.png)

## Detail view

Shows PID, name, user, threads, state, executable path and the kernel's OOM score
(`/proc/<pid>/oom_score`: the higher, the sooner the OOM killer picks the process), plus
RAM and swap history charts for the last 15 minutes. The footer shows the current RSS
and swap with the swap rate in parentheses. History is kept while the Processes tab
is open and dropped when the process exits.

The footer and the kill prompt show the shortcuts as key badges, like the status bar.

![Process detail](screenshots/issue-16/process-detail-oom-120x40.png)

| Key | Action |
|-----|--------|
| `k` | Ask to terminate the process |
| `y` | Confirm: sends `SIGTERM`; the view closes on success |
| `n` / `Esc` | Cancel the termination prompt |
| `Esc` / `q` | Close the view |

Signalling another user's process requires root. PID 0, PID 1 and swaptop itself
are always refused.

## Platform notes

Only Linux fills the Swap and Swap Δ columns; elsewhere they show `—`.
