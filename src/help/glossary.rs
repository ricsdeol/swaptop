//! The short glossary each tab's help ends with: `(term, definition)`.

use crate::app::Tab;

type Entry = (&'static str, &'static str);

#[rustfmt::skip]
const OVERVIEW: &[Entry] = &[
    ("Verdict", "One sentence that combines pressure, swap-in and how fast swap fills. Its level is the badge in the tab bar."),
    ("Available", "RAM that apps can still get without swapping: free memory plus cache the kernel can drop (MemAvailable)."),
    ("RAM used", "Total minus available. Droppable cache is not counted, so a high number is real use."),
    ("Swap used", "Pages moved out of RAM. Fine while they stay there, a problem when they keep coming back (see Swap in)."),
    ("Swap in", "Pages read back from swap per second. Sustained values mean apps are waiting on swap."),
    ("Swap out", "Pages written to swap per second. Bursts are normal when memory fills up."),
    ("Major faults", "Page faults that had to read from disk or swap. Spikes show apps loading pages they need right now."),
    ("PSI some", "Share of time at least one task waited for memory, averaged over 10 seconds."),
    ("PSI full", "Share of time all tasks waited for memory at once. Above a few percent it hurts."),
    ("zram", "Compressed swap that lives in RAM. Fast, but the pages it holds still cost some RAM."),
];

#[rustfmt::skip]
const PROCESSES: &[Entry] = &[
    ("Swap", "Pages of the process that live in swap (VmSwap). Idle apps often have plenty, and that is normal."),
    ("Swap \u{394}", "How fast that swap grew (+) or shrank (-) between the last two samples. A dash means no sample pair yet."),
    ("RSS", "Resident memory: the pages of the process that are in RAM right now."),
    ("Group", "Rows summed by app (executable), user or cgroup. \u{2192} opens a group and \u{2190} folds it."),
    ("OOM score", "How much the kernel's out-of-memory killer wants this process: mostly its share of memory, plus oom_score_adj. The highest score is killed first."),
];

#[rustfmt::skip]
const DEVICES: &[Entry] = &[
    ("Active", "Listed in /proc/swaps: the kernel is using it. Inactive devices were found by their swap header."),
    ("Priority", "Higher priority is filled first. Devices with the same priority take turns."),
    ("Overflow", "When the top priority device is full, new pages go to the next one, usually a disk, which is slower."),
    ("zram", "Compressed swap in RAM. The In RAM column is what it occupies, and Ratio is the stored size divided by that."),
    ("zswap", "A compressed cache in front of disk swap: pages that fit stay in RAM, the rest go to disk."),
    ("Swap file", "A file can be created and deleted from here (n, d). A partition cannot."),
];

#[rustfmt::skip]
const TUNING: &[Entry] = &[
    ("Swap setup", "How swap is arranged and what swaptop's rules suggest, each with evidence, cost and source. Nothing is applied on its own."),
    ("Current", "The value the kernel uses now, read from /proc/sys or /sys/module/zswap/parameters."),
    ("Default", "What the kernel uses when nothing sets the value. config means it depends on how the kernel was built."),
    ("Persisted", "Where the next boot gets the value: a sysctl.d file or the kernel command line. A dash means nothing sets it."),
    ("Apply", "Enter changes the live value at once. It is lost at reboot unless it is saved."),
    ("Save on boot", "s writes the live value to /etc/sysctl.d/90-swaptop.conf, which systemd-sysctl reads at boot."),
    ("Undo", "u restores the values the settings had the first time this session read the Tuning tab."),
    ("Read-only", "zswap settings persist only on the kernel command line, so swaptop shows them but does not change them."),
];

pub fn entries(tab: Tab) -> &'static [Entry] {
    match tab {
        Tab::Overview => OVERVIEW,
        Tab::Processes => PROCESSES,
        Tab::Devices => DEVICES,
        Tab::Tuning => TUNING,
    }
}
