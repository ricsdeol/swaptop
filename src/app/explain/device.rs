use super::{
    Assessment, CONFUSING_TERMS, Explanation, HOW_IT_ADDS_UP, RIGHT_NOW, SOURCES, Section,
    WHAT_IT_IS, WHAT_TO_DO, percent,
};
use crate::app::overflow::{FULL_PERCENT, Overflow, find_overflow, is_full};
use crate::app::verdict::PressureLevel;
use crate::app::{AppState, BootStatus};
use crate::format::format_bytes;
use crate::platform::{BootOrigin, CompressedSwap, SwapDevice, SwapKind, ZswapStatus};

const GIB: u64 = 1024 * 1024 * 1024;

pub(super) fn explain_device(state: &AppState, device: &SwapDevice) -> Explanation {
    let overflow = find_overflow(&state.devices);
    let spare = devices_with_room(state, device);
    let assessment = assess(device, overflow.as_ref(), &spare);
    let (summary, sections) = match (&device.compressed, device.kind) {
        _ if !device.active => (inactive_summary(device), inactive_sections(device)),
        (Some(compressed), _) => (
            vec![format!(
                "zram is a swap disk that lives in RAM and stores pages compressed. {} of pages use {} of RAM here{}.",
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used),
                compressed
                    .ratio()
                    .map_or(String::new(), |ratio| format!(" ({ratio:.1}x)")),
            )],
            zram_sections(state, device, compressed, overflow.as_ref()),
        ),
        (None, SwapKind::Zram) => (
            vec!["zram is a swap disk that lives in RAM. Its figures could not be read.".to_string()],
            vec![Section::new(
                SOURCES,
                vec!["/sys/block/<zram>/mm_stat could not be read, so the RAM cost and the ratio are unknown. Size, usage and priority come from /proc/swaps.".to_string()],
            )],
        ),
        (None, kind) => (
            vec![format!(
                "A swap {} on disk: {} of {} used, priority {}.",
                kind.to_string().to_lowercase(),
                format_bytes(device.used),
                format_bytes(device.total),
                device.priority
            )],
            disk_sections(state, device, overflow.as_ref()),
        ),
    };
    let status = state.boot_status(device);
    let mut sections = sections;
    add_to_section(&mut sections, CONFUSING_TERMS, boot_term(status));
    add_to_section(&mut sections, SOURCES, BOOT_SOURCE.to_string());
    let assessment = match status {
        BootStatus::Lost if assessment.level == PressureLevel::Ok && device.active => {
            Assessment::new(
                PressureLevel::Watch,
                "Active now, but nothing lists it for boot: after a reboot it will not be there (see Boot below).",
            )
        }
        _ => assessment,
    };
    Explanation {
        title: device.path.display().to_string(),
        summary,
        assessment,
        sections,
    }
}

pub(super) const BOOT_SOURCE: &str = "Boot column: /etc/fstab, the zram-generator configuration (zram-generator.conf and its .d directories under /etc, /run, /usr/lib and /usr/local/lib) and the enabled systemd .swap units, /etc/fstab is read again on every collection (each second), the zram-generator configuration and the systemd swap units about every 15 seconds and right after a change swaptop makes.";

/// Appends to a section, creating it in the usual order when the device had none.
fn add_to_section(sections: &mut Vec<Section>, heading: &'static str, paragraph: String) {
    match sections
        .iter_mut()
        .find(|section| section.heading == heading)
    {
        Some(section) => section.paragraphs.push(paragraph),
        None => {
            let position = sections
                .iter()
                .position(|section| section.heading == SOURCES)
                .unwrap_or(sections.len());
            sections.insert(position, Section::new(heading, vec![paragraph]));
        }
    }
}

fn boot_term(status: BootStatus<'_>) -> String {
    match status {
        BootStatus::From(BootOrigin::Fstab { line }) => format!(
            "Boot \"fstab \u{2713}\": /etc/fstab has a line for it ({line}), so the system activates it at every boot. b removes the line (needs root)."
        ),
        BootStatus::From(BootOrigin::ZramGenerator) => "Boot \"zram-gen\": systemd's zram-generator creates this device at every boot from its own configuration, not from /etc/fstab. swaptop does not edit it.".to_string(),
        BootStatus::From(BootOrigin::SystemdUnit { unit }) => format!(
            "Boot \"systemd\": the unit {unit} activates it at boot. swaptop only edits /etc/fstab, so it leaves the unit alone."
        ),
        BootStatus::Lost => "Boot \"\u{2717} lost\": it is active now, but /etc/fstab, zram-generator and the systemd swap units do not list it, so after a reboot it will not be there. b adds a line to /etc/fstab (needs root).".to_string(),
        BootStatus::Untraced => "Boot \"?\": swaptop does not know how this zram comes up at boot. It is not in /etc/fstab, zram-generator or a systemd swap unit, and distros have their own ways to create zram, so swaptop does not call it lost.".to_string(),
        BootStatus::NotListed => "Boot \"-\": it is not active and nothing lists it, so nothing is expected to start it at boot.".to_string(),
        BootStatus::Unknown => "Boot \"-\": the boot configuration has not been read yet.".to_string(),
    }
}

/// Where pages go instead of `device`: the other active devices that still have room, and of
/// those only the highest priority, because the kernel fills the lower ones last.
fn devices_with_room<'a>(state: &'a AppState, device: &SwapDevice) -> Vec<&'a SwapDevice> {
    let with_room: Vec<&SwapDevice> = state
        .devices
        .iter()
        .filter(|other| other.active && other.path != device.path && !is_full(other))
        .collect();
    let best = with_room.iter().map(|other| other.priority).max();
    with_room
        .into_iter()
        .filter(|other| Some(other.priority) == best)
        .collect()
}

fn assess(
    device: &SwapDevice,
    overflow: Option<&Overflow<'_>>,
    spare: &[&SwapDevice],
) -> Assessment {
    let compressed = device.kind == SwapKind::Zram;
    if !device.active {
        return Assessment::ok("Nothing to worry about: it is off.");
    }
    if let Some(overflow) = overflow.filter(|overflow| overflow.is_full(device)) {
        let slower = if overflow.next.iter().any(|next| next.kind != SwapKind::Zram) {
            ", which is slower"
        } else {
            ""
        };
        let tail = if compressed {
            " A bigger zram or less memory use would keep swap off the disk."
        } else {
            ""
        };
        return Assessment::new(
            PressureLevel::Watch,
            format!(
                "It is full, so the kernel now swaps to {}{slower}.{tail}",
                path_list(&overflow.next)
            ),
        );
    }
    if let Some(overflow) =
        overflow.filter(|overflow| overflow.takes_overflow(device) && !compressed)
    {
        return Assessment::new(
            PressureLevel::Watch,
            format!(
                "It takes the overflow of {}, so some pages now sit on disk, which is slower.",
                path_list(&overflow.full)
            ),
        );
    }
    if is_full(device) && !spare.is_empty() {
        return Assessment::ok(format!(
            "It is at least {FULL_PERCENT}% full, but {} still has room, so swapping goes on there.",
            path_list(spare)
        ));
    }
    if is_full(device) {
        return Assessment::new(
            PressureLevel::High,
            format!(
                "It is at least {FULL_PERCENT}% full and there is no other swap to spill into: new pages cannot be swapped out."
            ),
        );
    }
    match device.compressed.as_ref() {
        Some(compressed) => Assessment::ok(format!(
            "Plenty of room, and compression saves {} of RAM.",
            format_bytes(compressed.saved())
        )),
        None => Assessment::ok("Plenty of room."),
    }
}

fn path_list(devices: &[&SwapDevice]) -> String {
    devices
        .iter()
        .map(|device| device.path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn inactive_summary(device: &SwapDevice) -> Vec<String> {
    vec![format!(
        "A swap {} that is not active: the kernel is not swapping to it.",
        device.kind.to_string().to_lowercase()
    )]
}

fn inactive_sections(device: &SwapDevice) -> Vec<Section> {
    vec![
        Section::new(
            WHAT_IT_IS,
            vec![format!(
                "{} has a swap signature, so it can be used as swap, but it is not in the kernel's list of active swap areas. Its size is {}.",
                device.path.display(),
                format_bytes(device.total)
            )],
        ),
        Section::new(
            WHAT_TO_DO,
            vec!["Activating it (a, needs root) makes the kernel start using it, at the priority it gets by default.".to_string()],
        ),
        Section::new(
            SOURCES,
            vec!["Found by reading the swap signature in the first page of the file or partition, rescanned every 15 seconds. Active devices come from /proc/swaps.".to_string()],
        ),
    ]
}

fn disk_sections(
    state: &AppState,
    device: &SwapDevice,
    overflow: Option<&Overflow<'_>>,
) -> Vec<Section> {
    let free = device.total.saturating_sub(device.used);
    let used_percent = percent(device.used, device.total);
    let is_file = device.kind == SwapKind::File;
    let mut now = vec![format!(
        "It is {used_percent}% used, with {} free.",
        format_bytes(free)
    )];
    if let Some(overflow) = overflow {
        if overflow.is_full(device) {
            now.push(format!(
                "It is the top priority device and it is full, so new pages go to {}.",
                path_list(&overflow.next)
            ));
        } else if overflow.takes_overflow(device) {
            now.push(format!(
                "{} is full, so its share of the new pages lands here, on disk.",
                path_list(&overflow.full)
            ));
        }
    }
    let mut sections = vec![
        Section::new(
            WHAT_IT_IS,
            vec![
                "Swap on disk is storage the kernel uses as overflow for memory: pages nothing has touched for a while are written here to free RAM. A page costs nothing while it stays parked, and a real disk read when it is needed again, far slower than RAM or zram.".to_string(),
            ],
        ),
        Section::new(
            HOW_IT_ADDS_UP,
            vec![
                format!(
                    "Used {} of {} = {used_percent}%. Free {} = {} \u{2212} {}.",
                    format_bytes(device.used),
                    format_bytes(device.total),
                    format_bytes(free),
                    format_bytes(device.total),
                    format_bytes(device.used)
                ),
                format!(
                    "Priority {}: the kernel fills higher priorities first and moves to the next only when one is full. Devices with the same priority take turns.",
                    device.priority
                ),
            ],
        ),
        Section::new(RIGHT_NOW, now),
        Section::new(
            CONFUSING_TERMS,
            vec![
                "Used here is disk space, not RAM: swapping out to this device frees RAM, it does not take any.".to_string(),
                if is_file {
                    "A swap file is an ordinary file that the kernel treats as a device. swaptop can create and delete one (n, d); a partition cannot be deleted from here.".to_string()
                } else {
                    "A swap partition is a block device set aside for swap; it cannot be deleted from here.".to_string()
                },
            ],
        ),
        Section::new(
            WHAT_TO_DO,
            vec![
                "Nothing is needed while it has room. If pages keep coming back from it (Swap in in the Overview), faster swap such as zram or less memory use are the ways to avoid the disk.".to_string(),
            ],
        ),
        Section::new(
            SOURCES,
            vec![format!(
                "Size, used, priority and type: /proc/swaps, the line for {}. The percentage and the free space are computed by swaptop from them.",
                device.path.display()
            )],
        ),
    ];
    if let Some(zswap) = state
        .zswap
        .as_ref()
        .filter(|zswap| zswap.enabled && device.active)
    {
        add_zswap_in_front(&mut sections, zswap);
    }
    sections
}

/// What changes for a disk device when zswap sits in front of it.
fn add_zswap_in_front(sections: &mut Vec<Section>, zswap: &ZswapStatus) {
    add_to_section(sections, WHAT_IT_IS, "zswap is on and sits in front of this device: a page swapped out goes to a compressed pool in RAM first, and reaches the disk when the pool refuses it or writes it back.".to_string());
    if let Some(written_back) = zswap
        .counters
        .and_then(|counters| counters.written_back_pages)
    {
        add_to_section(
            sections,
            RIGHT_NOW,
            format!(
                "zswap has written {written_back} pages back from its pool to swap since boot, counting every swap device."
            ),
        );
    }
    // "Used here is disk space" stops being true with a pool in front of the device.
    if let Some(used_term) = sections
        .iter_mut()
        .find(|section| section.heading == CONFUSING_TERMS)
        .and_then(|section| section.paragraphs.first_mut())
    {
        *used_term = "Used here is swap space reserved on this device, not bytes written to it: with zswap, pages still in the pool in RAM count too, because the kernel reserves their place without writing them.".to_string();
    }
    add_to_section(sections, WHAT_TO_DO, "If the pool keeps reaching its limit while pages are read back from disk, a larger zswap.max_pool_percent on the kernel command line keeps more of them in RAM, at the cost of RAM for applications.".to_string());
    add_to_section(
        sections,
        SOURCES,
        "zswap: /sys/module/zswap/parameters/enabled, and zswpwb in /proc/vmstat (kernel 6.8+)."
            .to_string(),
    );
}

fn zram_sections(
    state: &AppState,
    device: &SwapDevice,
    compressed: &CompressedSwap,
    overflow: Option<&Overflow<'_>>,
) -> Vec<Section> {
    let name = device.path.file_name().map_or_else(
        || "zramN".to_string(),
        |name| name.to_string_lossy().to_string(),
    );
    let used_percent = percent(device.used, device.total);
    let full = overflow.is_some_and(|overflow| overflow.is_full(device)) || is_full(device);
    let spare = devices_with_room(state, device);
    let cost_per_gib = cost_of_extra_gib(compressed);

    let mut numbers = vec![
        format!(
            "Used {} of {} in the table counts every swap slot zram has in use, at the uncompressed size of the pages. It is not what zram costs in RAM.",
            format_bytes(device.used),
            format_bytes(device.total)
        ),
        match compressed.ratio() {
            Some(ratio) => format!(
                "{} is what the processes sent to zram, before compression, not counting pages that hold one repeated value, which take no memory at all (that is why it can be a little under Used). {} (In RAM) is the memory those pages really take, allocator overhead included. {ratio:.1}x = {} \u{f7} {}, and the saving of {} = {} \u{2212} {}.",
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used),
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used),
                format_bytes(compressed.saved()),
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used),
            ),
            None => format!(
                "{} is what the processes sent to zram, before compression; {} is the RAM it takes.",
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used)
            ),
        },
    ];
    if let Some(disksize) = compressed.disksize {
        numbers.push(format!(
            "Max size {} (disksize) limits the uncompressed size: zram is full at {} of pages, however little RAM they take ({} here).",
            format_bytes(disksize),
            format_bytes(disksize),
            format_bytes(compressed.ram_used)
        ));
    }
    if let Some(incompressible) = compressed.incompressible {
        numbers.push(format!(
            "Incompressible pages {}: pages that did not shrink at all and are stored as they are. They cost their full size in RAM and pull the ratio down.",
            format_bytes(incompressible)
        ));
    }

    let destination: Option<Vec<&SwapDevice>> =
        match overflow.filter(|overflow| overflow.is_full(device)) {
            Some(overflow) => Some(overflow.next.clone()),
            None if spare.is_empty() => None,
            None => Some(spare.clone()),
        };
    let now = if full {
        let full_figures = format!(
            "zram is {used_percent}% full ({} of {})",
            format_bytes(device.used),
            format_bytes(device.total)
        );
        vec![
            match destination {
                Some(destination) => format!(
                    "{full_figures}, so new swap goes to {}. {}",
                    path_list(&destination),
                    if destination.iter().any(|next| next.kind != SwapKind::Zram) {
                        "A page there costs a real disk read and write instead of a decompression in RAM."
                    } else {
                        "That is compressed swap in RAM too, so pages there stay fast."
                    }
                ),
                None => format!(
                    "{full_figures} and there is no other swap to spill into, so new pages cannot be swapped out."
                ),
            },
            "Pages already in zram stay there and stay fast.".to_string(),
        ]
    } else {
        vec![format!(
            "zram is {used_percent}% full, with room for {} more of uncompressed pages.",
            format_bytes(device.total.saturating_sub(device.used))
        )]
    };

    let extra_gib = match cost_per_gib {
        Some(cost) => format!(
            "At {:.1}x, each extra GiB of zram costs about {} of RAM once it is full.",
            compressed.ratio().unwrap_or_default(),
            format_bytes(cost)
        ),
        None => {
            "Each extra GiB of zram costs RAM in proportion to the compression ratio.".to_string()
        }
    };
    let actions = if full {
        vec![
            format!(
                "Make zram bigger: with systemd's zram-generator that is zram-size in /etc/systemd/zram-generator.conf. {extra_gib}"
            ),
            "Or use less memory: the Processes tab, sorted by Swap, shows what is parked in swap."
                .to_string(),
        ]
    } else {
        vec![format!(
            "Nothing is needed while it has room. If it fills up, a bigger zram is the usual answer. {extra_gib}"
        )]
    };

    let mut terms = vec![format!(
        "Priority {}: the kernel fills higher priorities first, so zram is used before a disk with a lower one.",
        device.priority
    )];
    if let Some(algorithm) = &compressed.algorithm {
        terms.push(format!(
            "{algorithm} is the compressor of this zram device, not the zswap one."
        ));
    }
    terms.extend(zswap_term(state.zswap.as_ref()));

    let mut sources = vec![format!(
        "{}: field 1 (orig_data_size) of /sys/block/{name}/mm_stat. {}: field 3 (mem_used_total) of the same file. The ratio and the saving are computed by swaptop from these two.",
        format_bytes(compressed.original),
        format_bytes(compressed.ram_used)
    )];
    if compressed.incompressible.is_some() {
        sources.push(
            "Incompressible pages: field 8 (huge_pages) of mm_stat, times the page size."
                .to_string(),
        );
    }
    sources.push(format!(
        "Max size: /sys/block/{name}/disksize. Compressor: /sys/block/{name}/comp_algorithm. Used, total and priority: /proc/swaps."
    ));
    if state.zswap.is_some() {
        sources.push(
            "zswap: /sys/module/zswap/parameters/enabled, compressor and max_pool_percent."
                .to_string(),
        );
    }

    vec![
        Section::new(
            WHAT_IT_IS,
            vec!["zram is a swap disk that lives in RAM. The kernel swaps pages to it like to any disk, but they are compressed on the way, so they take a fraction of their size in RAM. Reading one back is a decompression, far faster than a disk read.".to_string()],
        ),
        Section::new(HOW_IT_ADDS_UP, numbers),
        Section::new(RIGHT_NOW, now),
        Section::new(CONFUSING_TERMS, terms),
        Section::new(WHAT_TO_DO, actions),
        Section::new(SOURCES, sources),
    ]
}

/// RAM that one more GiB of uncompressed pages takes at the current ratio.
fn cost_of_extra_gib(compressed: &CompressedSwap) -> Option<u64> {
    if compressed.original == 0 {
        return None;
    }
    let cost = u128::from(GIB) * u128::from(compressed.ram_used) / u128::from(compressed.original);
    u64::try_from(cost).ok()
}

fn zswap_term(zswap: Option<&ZswapStatus>) -> Option<String> {
    let zswap = zswap?;
    let compressor = zswap
        .compressor
        .as_deref()
        .map_or(String::new(), |name| format!(", compressor {name}"));
    let pool = zswap.max_pool_percent.map_or(String::new(), |percent| {
        format!(", pool of at most {percent}% of RAM")
    });
    Some(if zswap.enabled {
        format!(
            "zswap is on{compressor}{pool}. It is a different mechanism from zram: a compressed cache in front of disk swap. With zram active the two are normally not combined, because zswap would compress pages a second time."
        )
    } else {
        format!(
            "zswap (off{compressor}{pool}) is a different mechanism from zram: a compressed cache in front of disk swap. It is off here, so its compressor and pool limit have no effect."
        )
    })
}
