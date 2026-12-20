# Overview Tab

The Overview tab (`1`) is the landing screen: two usage gauges, a memory history
chart and a one-line device summary.

![Overview tab](screenshots/issue-20/overview-full-120x40.png)

## Gauges

RAM and swap usage, once per second, both from the system memory counters. (The
`/proc/swaps` file feeds the device list and summary, not the gauges.) A machine
without swap shows `no swap configured`.

## Memory history

A rolling 120-second chart of RAM and swap usage in percent of their own totals. The
legend (`RAM`, `Swap`, `RAM = Swap`) is drawn once, in the block title. Where both
lines fall on the same terminal row the overlap colour is drawn on top, so neither
line hides the other.

Right after start the chart only holds a few seconds of data. A dim note in the
chart, `collecting… (Ns of 120s)`, says so until the window is full, and the x axis
label on the left (`-Ns`) grows with it.

![Overview right after start](screenshots/issue-20/overview-collecting-120x40.png)

History is in memory only and is lost when swaptop exits.

## Device summary

Count of swap devices, their total size and the uptime of swaptop itself.
