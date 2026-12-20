# Processes Tab

The Processes tab (`2`) lists user-space processes with memory and CPU usage.
Kernel threads are hidden. Process data is only collected while this tab is
open, once per second.

## Columns

| Column | Description |
|--------|-------------|
| PID    | Process ID |
| Name   | Process name |
| User   | Owner |
| RSS    | Resident memory (RAM) |
| Swap   | Swapped-out memory, from `VmSwap` in `/proc/PID/status` |
| CPU%   | CPU usage since the previous sample |

The sort column is marked `▾`.

## Footer hints

`j/k navigate  s sort  / filter  Enter details` share one line with the global hints
(`q quit  Tab next tab  1-3 switch tab`) when the width allows it, and wrap only when
it does not. While the filter is open the tab hints become `Enter/Esc exit filter` and
`Backspace delete char`.

![Processes tab](screenshots/issue-20/processes-120x40.png)

![Processes tab at 80x24](screenshots/issue-20/processes-80x24.png)

## Keys

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `s` | Cycle the sort column, always descending (Swap → CPU% → PID → Name → User → RSS → Swap) |
| `/` | Open the filter |
| `Enter` | Open the detail view of the selected process |

## Filter

`/` opens the filter bar. Typing narrows the list to processes whose name or
executable path contains the text, ignoring case. `Enter` or `Esc` closes the
bar and keeps the filter; open it again and use `Backspace` to change or clear it.

## Detail view

Shows PID, name, user, threads, state and executable path, plus RAM and swap
history charts for the last 15 minutes. History is kept while the Processes tab
is open and dropped when the process exits.

The footer and the kill prompt show the shortcuts as key badges, like the status bar.

![Process detail](screenshots/issue-20/detail-120x40.png)

| Key | Action |
|-----|--------|
| `k` | Ask to terminate the process |
| `y` | Confirm: sends `SIGTERM`; the view closes on success |
| `n` / `Esc` | Cancel the termination prompt |
| `Esc` / `q` | Close the view |

Signalling another user's process requires root. PID 0, PID 1 and swaptop itself
are always refused.

## Platform notes

Only Linux fills the Swap column; elsewhere it shows `—`.
