# Overview Tab

The Overview tab (`1`) is the landing screen: two usage gauges, a verdict on whether swap
is hurting the machine, the memory pressure and swap activity boxes, a memory history
chart and a one-line device summary.

![Overview tab](screenshots/issue-14/overview-120x40.png)

## Gauges

RAM and swap usage, once per second, both from the system memory counters. (The
`/proc/swaps` file feeds the device list and summary, not the gauges.) A machine
without swap shows `no swap configured`.

The RAM gauge ends with `avail <size>`, the kernel's `MemAvailable`: memory applications
can get without swapping. The `used` figure beside it is the total minus that available
memory, so page cache that the kernel can drop is not counted as used.

## Verdict

One line in plain language, with a symbol and colour, answering "is this swap a problem
right now?". 48% of swap in use means little by itself: gigabytes can sit untouched for
hours (harmless) or pages can move in and out every second (thrashing). The verdict reads
swap-in, PSI and the swap-out rate to tell the two apart. The same level shows as a
badge in the top right corner of the tab bar, on every tab:
`● pressure: ok`, `watch` or `high`.

A calm machine with 25 GiB parked in swap (`ok`), next to the `watch` state shown above:

![Overview in the ok state](screenshots/issue-14/overview-ok-120x40.png)

![Pressure badge on the Processes tab](screenshots/issue-14/processes-badge-120x40.png)

The first rule that matches wins, worst first. All thresholds are `pub` constants in
`src/app/verdict.rs` and are a first version to calibrate with real data.

| Level | Rule | Text |
|-------|------|------|
| high | swap free divided by the average swap-out rate is under `EXHAUSTION_MINUTES` (10) | `At this rate swap fills in ~N min.` |
| high | PSI `full` avg10 >= `PSI_FULL_HIGH_PERCENT` (5%) or `some` avg10 >= `PSI_SOME_HIGH_PERCENT` (20%) | `Memory is short. Apps are waiting on swap.` (without swap in use: `Memory is short, with no swap in use. Apps are stalling on reclaim.`) |
| watch | average swap-in >= `SWAP_IN_WATCH_PAGES_PER_SEC` (10 pg/s) or PSI `some` avg10 >= `PSI_SOME_WATCH_PERCENT` (5%) | `Swap is active. Apps that were idle may lag when you switch to them.` (without swap in use: `Memory is under some pressure. Apps may stall briefly.`) |
| ok | swap used is 0 | `No swap in use.` |
| ok | anything else, with swap in use | `X sits in swap, nothing read back in the last 60s. Normal.` or `... only N pages read back in the last 60s. Normal.` |
| ok | swap in use, no rate yet (first seconds) | `X sits in swap. Measuring swap activity…` |
| ok | swap in use, platform without swap counters | `X sits in swap. Swap activity is not available on this system.` |

Choices that go beyond the first draft of the rules:

- The rules are checked from the worst to the best, so a machine without swap but with
  high PSI is `high`, not "No swap in use". With no swap in use the exhaustion rule never
  applies.
- The swap-in and swap-out figures the verdict reads are averages over the last 10
  seconds, like PSI `avg10`. The numbers in the boxes below are the last collection
  interval, so they can read `in 0 pg/s` for a moment while the verdict still says swap is
  active.
- "Read back in the last 60s" counts the pages swapped in over the longest span observed,
  up to 60s; right after start the text says how many seconds it covers.
- The colour of the swap-in value follows the last interval, like the number; the verdict
  reads the 10-second average.
- Swap is assumed to fill at the swap-out rate. Pages that are read back often stay in the
  swap cache and keep their slot, so swap-in is not subtracted.

### Biggest swap-out

While the verdict is `watch` or `high`, a second row names the process whose swap grows
fastest, so the verdict also says whose swap is growing and not only that memory is under
pressure (the biggest growth is a lead, not proof of what causes the pressure):

```
│ ▲ Memory is short. Apps are waiting on swap.                                  │
│   Biggest swap-out: insync (+12 MiB/s). Press 2 for processes, i to explain.  │
```

- **Where the rate comes from:** `VmSwap` in `/proc/<pid>/status`, the growth between the
  last two collections of that process (about a second apart), the same figure as the
  `Swap Δ` column of the Processes tab. Press `2`, clear the filter, use no grouping and sort
  by `Swap Δ` to see the same process on top; `i` on it explains its swap.
- **When it shows:** only with a process whose swap is growing. A process with a flat or
  shrinking swap, or one seen once, is never named, and without any the row is absent.
  It appears a couple of seconds after the verdict leaves `ok`, because the rate needs
  two collections.
- **Cost:** the processes are read only on the Processes tab, as before, and, on the other
  tabs, only while the verdict is `watch` or `high`. In `ok` nothing extra is read. When
  the verdict goes back to `ok` the collection stops (a collection still in flight at that
  moment is discarded when it lands). The samples taken before are kept, but only count for
  a rate when they are no more than 5 s before the next one, so a stale sample never becomes a
  false rate if the pressure comes back later.
- **Small terminals:** the row is the first thing to go. It needs a row beyond the minimum
  of the compact layout (16 rows for the tab) and takes one from the chart in the full one,
  so it is never shown in the minimal layout, and where the hints do not
  fit (under 77 columns, 79 inside the box) it drops the `Press 2 ...` hints and keeps the
  process and its rate.
- **Explanation (`i`) on the Verdict panel:** names the process (with its pid, its rate and
  how much of it is in swap), says to find it in the Processes tab and press `i` on it, and
  lists `VmSwap` as the source.

![Biggest swap-out in the verdict](screenshots/issue-29/overview-watch-120x40.png)

The compact layout (80x24) keeps the row between the verdict and the metrics line:

![Biggest swap-out at 80x24](screenshots/issue-29/overview-watch-80x24.png)

The explanation of the Verdict panel (`i`), scrolled to the part that names the process
and the source of the rate:

![Verdict explanation naming the process](screenshots/issue-29/explain-verdict-12-120x40.png)

On a calm machine nothing changes (and no process is read outside the Processes tab):

![Overview in the ok state](screenshots/issue-29/overview-ok-120x40.png)

These captures of the `watch` and `high` states come from the render tests, with a
fixture, because provoking memory pressure on a real machine is not part of the check.

## Pressure (PSI)

`/proc/pressure/memory`, read every second: `some` is the share of time at least one task
stalled waiting for memory, `full` the share of time every non-idle task stalled at once.
Each row shows the 10-second average (coloured by the same thresholds as the verdict),
a sparkline of that average, and the 60-second and 5-minute averages.

The kernel needs 4.20+ with `CONFIG_PSI`, and some distributions boot with `psi=0`. Without
the file the box says `PSI unavailable` and the verdict falls back to the swap activity.

## Swap activity

From `/proc/vmstat`, the counters `pswpin`, `pswpout` and `pgmajfault` since boot. Each
value is the delta between two collections divided by the time between them. Swap-in and
swap-out are in pages per second (`pg/s`, `1.2k` above a thousand; one page is typically
4 KiB) and major faults in faults per second (`/s`). Each has a sparkline.

There is no rate on the first sample or when a counter goes backwards, and the box shows
`--`. Two samples less than half a second apart (the first tick fires right after the
startup snapshot) are not turned into a rate: the second one is skipped and the previous
rate stays on screen. If the platform stops reporting PSI or the counters, the matching
sparkline history is cleared.

A sparkline covers the same 120-second window as the chart. When it is narrower than the
samples, each bar shows the peak of the samples it covers. Its tallest bar never scales
below the watch threshold (5% for PSI, 10 pg/s for swap-in), so noise does not fill the
cell and a full bar means the threshold was reached.

## Small terminals

| Rows available to the tab | What shows |
|---------------------------|------------|
| 24 or more | verdict box, the two boxes, chart, summary (one more row, in the box, for the biggest swap-out, taken from the chart at 24) |
| 15 to 23 | the verdict line and one line with the PSI and activity figures, chart, summary (one more row under the verdict for the biggest swap-out, from 16) |
| fewer | the gauges and the verdict line |

![Overview at 80x24](screenshots/issue-14/overview-80x24.png)

In a terminal too short for any tab content (40x8) only the badge in the tab bar remains.

![Overview at 40x8](screenshots/issue-14/overview-40x8.png)

## Memory history

A rolling 120-second chart of RAM and swap usage in percent of their own totals. The
legend (`RAM`, `Swap`, `RAM = Swap`) is drawn once, in the block title. Where both
lines fall on the same terminal row the overlap colour is drawn on top, so neither
line hides the other.

Right after start the chart only holds a few seconds of data. A dim note in the
chart, `collecting… (Ns of 120s)`, says so until the window is full, and the x axis
label on the left (`-Ns`) grows with it.

![Overview right after start](screenshots/issue-20/overview-collecting-120x40.png)

History, including the pressure and activity series (same capacity), is in memory only and
is lost when swaptop exits.

## Device summary

Count of swap devices, their total size and the uptime of swaptop itself.
