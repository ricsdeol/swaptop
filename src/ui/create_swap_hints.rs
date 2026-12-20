//! What the wizard says next to its fields: the filesystem and free space of the path, a
//! suggested size and the priorities in use. Pure functions of the modal and the state, so
//! the view only draws them.

use crate::app::AppState;
use crate::create_swap::{CreateSwapField, CreateSwapModal};
use crate::platform::fstab;
use crate::platform::{ExistingTarget, SwapKind, SwapPriority, TargetInspection, required_space};
use crate::ui::design;

const GIB: u64 = 1024 * 1024 * 1024;
const SMALL_MACHINE_RAM: u64 = 2 * GIB;
const MEDIUM_MACHINE_RAM: u64 = 8 * GIB;
const MAX_OVERFLOW_ON_ZRAM: u64 = 4 * GIB;
const MAX_SPIKE_BUFFER: u64 = 16 * GIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Notice,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub text: String,
    pub severity: Severity,
}

impl Hint {
    fn notice(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            severity: Severity::Notice,
        }
    }

    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            severity: Severity::Warning,
        }
    }
}

/// Everything the wizard form shows besides the fields themselves.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WizardHints {
    pub path: Option<Hint>,
    pub size: Option<Hint>,
    pub priority: Option<Hint>,
    /// The line `On boot` will add to `/etc/fstab`.
    pub fstab_line: Option<String>,
    /// Longer remarks under the fields, wrapped by the view.
    pub notes: Vec<Hint>,
}

pub fn wizard_hints(
    modal: &CreateSwapModal,
    focused: CreateSwapField,
    state: &AppState,
) -> WizardHints {
    let path = modal.path_input.value().trim();
    let inspection = modal.target.for_display(path);
    let typed_priority = modal.priority_input.value().trim().parse::<i32>().ok();
    let suggestion = state.current.as_ref().map(|current| {
        suggest_size(
            current.ram.total,
            has_active_zram(state),
            inspection.and_then(|inspection| inspection.free_bytes),
        )
    });

    let mut notes: Vec<Hint> = inspection
        .iter()
        .flat_map(|found| btrfs_note(found))
        .collect();
    if matches!(focused, CreateSwapField::Size | CreateSwapField::SizeUnit)
        && let Some(suggestion) = &suggestion
    {
        notes.push(Hint::notice(suggestion.reason.clone()));
    }

    WizardHints {
        path: path_hint(path, modal),
        size: size_hint(modal, suggestion.as_ref(), inspection),
        priority: priority_hint(state, typed_priority),
        fstab_line: modal
            .on_boot
            .then(|| fstab_preview(path, typed_priority))
            .flatten(),
        notes,
    }
}

fn path_hint(path: &str, modal: &CreateSwapModal) -> Option<Hint> {
    if path.is_empty() {
        return None;
    }
    let inspection = modal.target.for_display(path)?;
    if !inspection.directory_exists {
        return Some(Hint::warning("directory not found"));
    }
    match modal.target.exact(path).map(|exact| exact.existing) {
        Some(ExistingTarget::SwapFile) => {
            return Some(Hint::notice("already swap: Create activates it"));
        }
        Some(ExistingTarget::Other) => return Some(Hint::warning("exists and is not swap")),
        _ => {}
    }
    let mut parts: Vec<String> = inspection.filesystem.iter().cloned().collect();
    parts.extend(
        inspection
            .free_bytes
            .map(|bytes| format!("{} free", design::format_bytes(bytes))),
    );
    (!parts.is_empty()).then(|| Hint::notice(parts.join(" · ")))
}

fn size_hint(
    modal: &CreateSwapModal,
    suggestion: Option<&SizeSuggestion>,
    inspection: Option<&TargetInspection>,
) -> Option<Hint> {
    let typed_bytes = modal
        .size_input
        .value()
        .trim()
        .parse::<u64>()
        .ok()
        .and_then(|value| value.checked_mul(modal.size_unit.multiplier()));
    if already_swap(modal) {
        return None;
    }
    let free = inspection.and_then(|found| found.free_bytes);
    if let (Some(typed), Some(free)) = (typed_bytes, free)
        && required_space(typed) > free
    {
        return Some(Hint::warning(format!(
            "does not fit: {} free",
            design::format_bytes(free)
        )));
    }
    let suggestion = suggestion?;
    Some(if suggestion.bytes == 0 {
        Hint::warning("no whole GiB fits")
    } else {
        Hint::notice(format!(
            "suggested: {}",
            design::format_bytes(suggestion.bytes)
        ))
    })
}

fn already_swap(modal: &CreateSwapModal) -> bool {
    modal
        .target
        .exact(modal.path_input.value().trim())
        .is_some_and(|exact| exact.existing == ExistingTarget::SwapFile)
}

/// Who already holds which priority, and a warning when the typed one would put a disk file
/// ahead of a zram.
fn priority_hint(state: &AppState, typed: Option<i32>) -> Option<Hint> {
    let mut active: Vec<_> = state
        .devices
        .iter()
        .filter(|device| device.active)
        .collect();
    active.sort_by_key(|device| std::cmp::Reverse(device.priority));
    let name = |device: &crate::platform::SwapDevice| {
        device.path.file_name().map_or_else(
            || device.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    if let Some(typed) = typed
        && let Some(zram) = active
            .iter()
            .find(|device| device.kind == SwapKind::Zram && i32::from(device.priority) <= typed)
    {
        return Some(Hint::warning(format!(
            "outranks {} ({}): disk first",
            name(zram),
            zram.priority
        )));
    }
    let uses: Vec<String> = active
        .iter()
        .map(|device| format!("{} uses {}", name(device), device.priority))
        .collect();
    (!uses.is_empty()).then(|| Hint::notice(uses.join(", ")))
}

fn btrfs_note(inspection: &TargetInspection) -> Option<Hint> {
    if !inspection.is_btrfs() {
        return None;
    }
    Some(match inspection.btrfs_nodatacow {
        Some(true) => Hint::notice("btrfs: the directory is nodatacow, as swapon needs."),
        Some(false) => Hint::warning(
            "btrfs: the directory is copy-on-write. swaptop does not run chattr +C: do it on the directory first.",
        ),
        None => Hint::warning(
            "btrfs: swapon needs a nodatacow directory (chattr +C) and swaptop could not tell if this one is.",
        ),
    })
}

fn fstab_preview(path: &str, typed_priority: Option<i32>) -> Option<String> {
    if path.is_empty() || !path.starts_with('/') || path.chars().any(char::is_whitespace) {
        return None;
    }
    let priority = SwapPriority::try_from(typed_priority?).ok()?.get();
    fstab::swap_line(std::path::Path::new(path), Some(priority)).ok()
}

fn has_active_zram(state: &AppState) -> bool {
    state
        .devices
        .iter()
        .any(|device| device.active && device.kind == SwapKind::Zram)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeSuggestion {
    /// Whole GiB, or zero when not even one fits.
    pub bytes: u64,
    pub reason: String,
}

/// A size to start from, in whole GiB: with a zram only the overflow needs room, a small
/// machine wants twice its RAM, and a big one a quarter of it. The free space has the last word.
pub fn suggest_size(ram: u64, has_zram: bool, free_bytes: Option<u64>) -> SizeSuggestion {
    let (wanted, reason) = if has_zram {
        let size = (ram / 4).clamp(GIB, MAX_OVERFLOW_ON_ZRAM);
        (
            size,
            "zram present: {size} is enough for overflow".to_string(),
        )
    } else if ram <= SMALL_MACHINE_RAM {
        (
            ram * 2,
            "twice the RAM, as a small machine needs".to_string(),
        )
    } else if ram <= MEDIUM_MACHINE_RAM {
        (ram, "as much as the RAM".to_string())
    } else {
        (
            (ram / 4).clamp(MEDIUM_MACHINE_RAM, MAX_SPIKE_BUFFER),
            "a quarter of it covers spikes, hibernation needs the whole RAM".to_string(),
        )
    };
    let whole_gib = wanted.max(GIB).div_ceil(GIB) * GIB;
    let ram_text = design::format_bytes(ram);
    let fitting = free_bytes
        .filter(|free| required_space(whole_gib) > *free)
        .map(|free| (free - free / 11) / GIB * GIB);
    match fitting {
        Some(bytes) => SizeSuggestion {
            bytes,
            reason: format!(
                "RAM {ram_text}: {} fit in {} free",
                if bytes == 0 {
                    "no whole GiB".to_string()
                } else {
                    design::format_bytes(bytes)
                },
                design::format_bytes(free_bytes.unwrap_or_default())
            ),
        },
        None => SizeSuggestion {
            bytes: whole_gib,
            reason: format!(
                "RAM {ram_text}, {}",
                reason.replace("{size}", &design::format_bytes(whole_gib))
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_helpers::{make_caps, make_device, make_snapshot};
    use crate::platform::{MemSnapshot, SwapDevice, SwapInfo};
    use rstest::rstest;

    const MIB: u64 = 1024 * 1024;

    #[rstest]
    #[case::with_zram(30 * GIB, true, None, 4 * GIB)]
    #[case::with_zram_on_a_small_machine(2 * GIB, true, None, GIB)]
    #[case::tiny_ram(GIB, false, None, 2 * GIB)]
    #[case::small_ram_is_doubled(2 * GIB, false, None, 4 * GIB)]
    #[case::medium_ram_matches(8 * GIB, false, None, 8 * GIB)]
    #[case::big_ram_gets_a_quarter(30 * GIB, false, None, 8 * GIB)]
    #[case::just_past_medium_does_not_shrink(9 * GIB, false, None, 8 * GIB)]
    #[case::huge_ram_is_capped(256 * GIB, false, None, 16 * GIB)]
    #[case::odd_ram_rounds_up_to_whole_gib(3 * GIB / 2, false, None, 3 * GIB)]
    #[case::free_space_has_the_last_word(30 * GIB, false, Some(5 * GIB), 4 * GIB)]
    #[case::free_space_too_small_for_a_gib(30 * GIB, false, Some(GIB), 0)]
    #[case::plenty_of_room_changes_nothing(30 * GIB, false, Some(100 * GIB), 8 * GIB)]
    fn the_suggestion_follows_ram_zram_and_room(
        #[case] ram: u64,
        #[case] has_zram: bool,
        #[case] free: Option<u64>,
        #[case] expected: u64,
    ) {
        assert_eq!(suggest_size(ram, has_zram, free).bytes, expected);
    }

    #[test]
    fn a_suggestion_always_fits_what_it_was_given() {
        for free in [GIB, 2 * GIB, 3 * GIB + 1, 5 * GIB, 100 * GIB] {
            let suggestion = suggest_size(30 * GIB, false, Some(free));
            assert!(required_space(suggestion.bytes) <= free, "free {free}");
        }
    }

    #[test]
    fn the_reason_names_the_ram_and_why() {
        assert_eq!(
            suggest_size(30 * GIB, true, None).reason,
            "RAM 30 GiB, zram present: 4 GiB is enough for overflow"
        );
        assert_eq!(
            suggest_size(30 * GIB, false, Some(2 * GIB)).reason,
            "RAM 30 GiB: 1 GiB fit in 2 GiB free"
        );
        assert_eq!(
            suggest_size(30 * GIB, false, Some(MIB)).reason,
            "RAM 30 GiB: no whole GiB fit in 1 MiB free"
        );
    }

    fn state_with(devices: Vec<SwapDevice>) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        state.handle_action(crate::actions::Action::UpdateSnapshot(MemSnapshot {
            ram: SwapInfo::new(30 * GIB, 8 * GIB),
            devices,
            ..make_snapshot()
        }));
        state
    }

    fn zram(priority: i16) -> SwapDevice {
        SwapDevice {
            kind: SwapKind::Zram,
            priority,
            ..make_device("/dev/zram0")
        }
    }

    fn disk(path: &str, priority: i16) -> SwapDevice {
        SwapDevice {
            priority,
            ..make_device(path)
        }
    }

    fn inspection(path: &str) -> TargetInspection {
        TargetInspection {
            path: path.into(),
            directory_exists: true,
            filesystem: Some("ext4".into()),
            free_bytes: Some(112 * GIB),
            existing: ExistingTarget::Missing,
            btrfs_nodatacow: None,
        }
    }

    fn modal_for(path: &str, found: Option<TargetInspection>) -> CreateSwapModal {
        let mut modal = CreateSwapModal {
            path_input: tui_input::Input::from(path),
            ..CreateSwapModal::default()
        };
        if let Some(found) = found {
            modal.target.accept(found, path);
        }
        modal
    }

    fn hints(modal: &CreateSwapModal, state: &AppState) -> WizardHints {
        wizard_hints(modal, CreateSwapField::Path, state)
    }

    #[test]
    fn the_path_hint_gives_the_filesystem_and_the_free_space() {
        let state = state_with(vec![]);
        let modal = modal_for("/swap1", Some(inspection("/swap1")));

        assert_eq!(
            hints(&modal, &state).path,
            Some(Hint::notice("ext4 · 112 GiB free"))
        );
    }

    #[test]
    fn without_a_path_or_an_answer_there_is_no_path_hint() {
        let state = state_with(vec![]);

        assert_eq!(hints(&modal_for("", None), &state).path, None);
        assert_eq!(hints(&modal_for("/swap1", None), &state).path, None);
    }

    #[test]
    fn the_hint_stays_while_the_file_name_is_being_typed() {
        let state = state_with(vec![]);
        let mut modal = modal_for("/swap1", Some(inspection("/swap1")));
        modal.path_input = tui_input::Input::from("/swap12");

        assert_eq!(
            hints(&modal, &state).path,
            Some(Hint::notice("ext4 · 112 GiB free"))
        );
    }

    #[test]
    fn the_hint_goes_when_the_directory_changes() {
        let state = state_with(vec![]);
        let mut modal = modal_for("/swap1", Some(inspection("/swap1")));
        modal.path_input = tui_input::Input::from("/mnt/swap1");

        assert_eq!(hints(&modal, &state).path, None);
    }

    #[rstest]
    #[case::missing_directory(
        TargetInspection { directory_exists: false, ..inspection("/x/swap") },
        Hint::warning("directory not found")
    )]
    #[case::existing_swap(
        TargetInspection { existing: ExistingTarget::SwapFile, ..inspection("/x/swap") },
        Hint::notice("already swap: Create activates it")
    )]
    #[case::existing_other(
        TargetInspection { existing: ExistingTarget::Other, ..inspection("/x/swap") },
        Hint::warning("exists and is not swap")
    )]
    #[case::only_the_filesystem(
        TargetInspection { free_bytes: None, ..inspection("/x/swap") },
        Hint::notice("ext4")
    )]
    fn the_path_hint_reports_what_is_in_the_way(
        #[case] found: TargetInspection,
        #[case] expected: Hint,
    ) {
        let state = state_with(vec![]);
        let modal = modal_for("/x/swap", Some(found));

        assert_eq!(hints(&modal, &state).path, Some(expected));
    }

    #[test]
    fn the_size_hint_suggests_a_size_from_the_ram_and_the_room() {
        let state = state_with(vec![zram(100)]);
        let modal = modal_for("/swap1", Some(inspection("/swap1")));

        assert_eq!(
            hints(&modal, &state).size,
            Some(Hint::notice("suggested: 4 GiB"))
        );
    }

    #[test]
    fn the_size_hint_warns_when_the_typed_size_does_not_fit() {
        let state = state_with(vec![]);
        let mut modal = modal_for(
            "/swap1",
            Some(TargetInspection {
                free_bytes: Some(3 * GIB),
                ..inspection("/swap1")
            }),
        );
        modal.size_input = tui_input::Input::from("4");

        assert_eq!(
            hints(&modal, &state).size,
            Some(Hint::warning("does not fit: 3 GiB free"))
        );
    }

    #[test]
    fn an_existing_swap_file_gets_no_size_hint() {
        let state = state_with(vec![]);
        let mut modal = modal_for(
            "/swap1",
            Some(TargetInspection {
                free_bytes: Some(GIB),
                existing: ExistingTarget::SwapFile,
                ..inspection("/swap1")
            }),
        );
        modal.size_input = tui_input::Input::from("4");

        assert_eq!(hints(&modal, &state).size, None);
    }

    #[test]
    fn the_priority_hint_lists_who_holds_what_highest_first() {
        let state = state_with(vec![disk("/dev/nvme0n1p1", -1), zram(100)]);
        let modal = modal_for("/swap1", None);

        assert_eq!(
            hints(&modal, &state).priority,
            Some(Hint::notice("zram0 uses 100, nvme0n1p1 uses -1"))
        );
    }

    #[test]
    fn a_priority_at_or_above_the_zram_is_flagged() {
        let state = state_with(vec![zram(100)]);
        let mut modal = modal_for("/swap1", None);
        modal.priority_input = tui_input::Input::from("100");

        assert_eq!(
            hints(&modal, &state).priority,
            Some(Hint::warning("outranks zram0 (100): disk first"))
        );
    }

    #[test]
    fn a_priority_below_the_zram_is_only_listed() {
        let state = state_with(vec![zram(100)]);
        let mut modal = modal_for("/swap1", None);
        modal.priority_input = tui_input::Input::from("10");

        assert_eq!(
            hints(&modal, &state).priority,
            Some(Hint::notice("zram0 uses 100"))
        );
    }

    #[test]
    fn inactive_devices_hold_no_priority() {
        let state = state_with(vec![SwapDevice {
            active: false,
            ..disk("/dev/sda2", 5)
        }]);

        assert_eq!(hints(&modal_for("/swap1", None), &state).priority, None);
    }

    #[test]
    fn on_boot_previews_the_exact_line_for_the_typed_priority() {
        let state = state_with(vec![]);
        let modal = modal_for("/swap1", None);

        assert_eq!(
            hints(&modal, &state).fstab_line.as_deref(),
            Some("/swap1  none  swap  defaults,pri=0  0  0")
        );
    }

    #[test]
    fn a_negative_priority_is_left_out_of_the_line() {
        let state = state_with(vec![]);
        let mut modal = modal_for("/swap1", None);
        modal.priority_input = tui_input::Input::from("-1");

        assert_eq!(
            hints(&modal, &state).fstab_line.as_deref(),
            Some("/swap1  none  swap  defaults  0  0")
        );
    }

    #[rstest]
    #[case::too_high("99999")]
    #[case::below_the_kernel_default("-5")]
    #[case::empty("")]
    #[case::text("high")]
    fn a_priority_the_wizard_rejects_has_no_line_preview(#[case] priority: &str) {
        let state = state_with(vec![]);
        let mut modal = modal_for("/swap1", None);
        modal.priority_input = tui_input::Input::from(priority);

        assert_eq!(hints(&modal, &state).fstab_line, None);
    }

    #[test]
    fn nothing_known_about_a_target_hints_at_no_missing_directory() {
        let state = state_with(vec![]);
        let modal = modal_for("/swap1", Some(TargetInspection::unknown("/swap1".into())));

        assert_eq!(hints(&modal, &state).path, None);
    }

    #[rstest]
    #[case::unticked(false, "/swap1")]
    #[case::no_path(true, "")]
    #[case::relative(true, "swap1")]
    #[case::spaces(true, "/my swap")]
    fn without_a_usable_path_or_with_on_boot_off_there_is_no_line(
        #[case] on_boot: bool,
        #[case] path: &str,
    ) {
        let state = state_with(vec![]);
        let mut modal = modal_for(path, None);
        modal.on_boot = on_boot;

        assert_eq!(hints(&modal, &state).fstab_line, None);
    }

    fn btrfs(nodatacow: Option<bool>) -> TargetInspection {
        TargetInspection {
            filesystem: Some("btrfs".into()),
            btrfs_nodatacow: nodatacow,
            ..inspection("/swap1")
        }
    }

    #[rstest]
    #[case::ready(Some(true), Severity::Notice, "nodatacow")]
    #[case::cow(Some(false), Severity::Warning, "copy-on-write")]
    #[case::unknown(None, Severity::Warning, "could not tell")]
    fn btrfs_gets_a_note_that_says_what_to_do(
        #[case] nodatacow: Option<bool>,
        #[case] severity: Severity,
        #[case] fragment: &str,
    ) {
        let state = state_with(vec![]);
        let modal = modal_for("/swap1", Some(btrfs(nodatacow)));

        let notes = hints(&modal, &state).notes;

        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].severity, severity);
        assert!(notes[0].text.contains(fragment), "{}", notes[0].text);
    }

    #[test]
    fn other_filesystems_get_no_note() {
        let state = state_with(vec![]);
        let modal = modal_for("/swap1", Some(inspection("/swap1")));

        assert!(hints(&modal, &state).notes.is_empty());
    }

    #[test]
    fn the_reason_of_the_suggestion_shows_while_the_size_is_focused() {
        let state = state_with(vec![zram(100)]);
        let modal = modal_for("/swap1", None);

        let notes = wizard_hints(&modal, CreateSwapField::Size, &state).notes;

        assert_eq!(
            notes,
            [Hint::notice(
                "RAM 30 GiB, zram present: 4 GiB is enough for overflow"
            )]
        );
        assert!(hints(&modal, &state).notes.is_empty());
    }

    #[test]
    fn a_fresh_modal_has_no_hints_without_devices() {
        let state = state_with(vec![]);

        let found = hints(&CreateSwapModal::default(), &state);

        assert_eq!(found.path, None);
        assert_eq!(found.priority, None);
    }
}
