/// Vertical gap between the main chrome sections (tab bar ↕ content ↕ status bar).
/// Must be ≥ 2 so that INNER_GAP = OUTER_GAP / 2 ≥ 1.
pub const OUTER_GAP: u16 = 2;

/// Vertical gap between sub-sections inside any tab view.
/// Always half of OUTER_GAP so inner spacing is subordinate to outer spacing.
pub const INNER_GAP: u16 = OUTER_GAP / 2;

const _: () = assert!(
    INNER_GAP >= 1,
    "OUTER_GAP must be ≥ 2 so INNER_GAP is visible"
);
