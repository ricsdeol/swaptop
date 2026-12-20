use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::app::verdict::PressureLevel;
use crate::format::NOTICEABLE_RATE_BYTES_PER_SEC;

/// Where a popover may sit: below the tab bar and above the footer when the terminal has the
/// rows for it, and over everything but one row at each edge when it does not. The footer
/// is at most two rows tall (a longer status message is cut), and both are kept free.
pub fn popover_area(frame: Rect) -> Rect {
    const MIN_ROWS_BELOW_TAB_BAR: u16 = 10;
    let tab_bar = super::TAB_BAR_HEIGHT;
    let footer = super::statusbar::MAX_HINT_ROWS;
    let (top, bottom) = if frame.height >= tab_bar + footer + MIN_ROWS_BELOW_TAB_BAR {
        (tab_bar, footer)
    } else {
        (1, 1)
    };
    Rect {
        y: frame.y + top.min(frame.height),
        height: frame.height.saturating_sub(top + bottom),
        ..frame
    }
}

/// Marks the focused panel of the Overview.
pub const FOCUS_MARKER: &str = "\u{25b8}";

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

/// Secondary text: labels, hints, borders.
pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// Regular text that is neither a label nor a highlight.
pub fn body() -> Style {
    Style::default().fg(Color::White)
}

pub fn success() -> Style {
    Style::default().fg(Color::Green)
}

pub fn warning() -> Style {
    Style::default().fg(Color::Yellow)
}

pub fn warning_strong() -> Style {
    warning().add_modifier(Modifier::BOLD)
}

pub fn danger() -> Style {
    Style::default().fg(Color::Red)
}

pub fn danger_strong() -> Style {
    danger().add_modifier(Modifier::BOLD)
}

/// Borders of the main chrome and of the modals that show information.
pub fn border_focus() -> Style {
    Style::default().fg(Color::Cyan)
}

/// Neutral emphasis that carries no good or bad meaning.
pub fn highlight() -> Style {
    Style::default().fg(Color::Cyan)
}

pub fn ram_series() -> Style {
    Style::default().fg(Color::Cyan)
}

pub fn swap_series() -> Style {
    Style::default().fg(Color::Yellow)
}

pub fn process_swap_series() -> Style {
    Style::default().fg(Color::Magenta)
}

/// Stretches where the RAM and swap lines share a cell.
pub fn overlap_series() -> Style {
    Style::default().fg(Color::White)
}

/// Verdict text and the pressure badge for each level.
pub fn pressure_level(level: PressureLevel) -> Style {
    match level {
        PressureLevel::Ok => success(),
        PressureLevel::Watch => warning_strong(),
        PressureLevel::High => danger_strong(),
    }
}

/// A metric value against its watch and high thresholds, both inclusive.
pub fn threshold(value: f64, watch: f64, high: f64) -> Style {
    if value >= high {
        danger()
    } else if value >= watch {
        warning()
    } else {
        success()
    }
}

/// Bars of the pressure and swap-activity sparklines.
pub fn sparkline() -> Style {
    highlight()
}

/// The number in front of a tab name.
pub fn tab_index() -> Style {
    warning_strong()
}

pub fn tab_selected() -> Style {
    accent().add_modifier(Modifier::UNDERLINED)
}

/// Foreground-only style for a colour computed at render time.
pub fn colored(color: Color) -> Style {
    Style::default().fg(color)
}

/// Executable path next to a process name.
pub fn exe_path(row_selected: bool) -> Style {
    if row_selected {
        colored(Color::Gray)
    } else {
        dim()
    }
}

/// Secondary text inside a table cell: the plain dim colour would vanish on the selected row.
pub fn dim_in_row(row_selected: bool) -> Style {
    if row_selected {
        colored(Color::Gray)
    } else {
        dim()
    }
}

/// Values and headings that must stand out.
pub fn strong() -> Style {
    Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD)
}

/// Titles and table headers.
pub fn accent() -> Style {
    Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

/// Device table column headers.
pub fn column_header() -> Style {
    Style::default()
        .fg(Color::DarkGray)
        .add_modifier(Modifier::BOLD)
}

/// The highlighted table row.
pub fn selected_row() -> Style {
    Style::default()
        .bg(Color::DarkGray)
        .add_modifier(Modifier::BOLD)
}

/// The selection marker laid over the table highlight.
pub fn table_highlight() -> Style {
    Style::default().add_modifier(Modifier::REVERSED)
}

/// The key in a "key description" hint.
pub fn key_hint() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

pub fn key_span(key: &str) -> Span<'static> {
    Span::styled(format!(" {key} "), key_hint())
}

pub fn description_span(description: &str) -> Span<'static> {
    Span::styled(description.to_string(), dim())
}

pub fn usage_color(percent: f32) -> Color {
    if percent < 60.0 {
        Color::Green
    } else if percent < 80.0 {
        Color::Yellow
    } else {
        Color::Red
    }
}

const GAUGE_TRACK: Color = Color::DarkGray;

pub fn gauge_fill(fill: Color) -> Style {
    Style::default().fg(fill).bg(GAUGE_TRACK)
}

/// Label cell of a usage gauge, readable on the fill when `on_fill` and on the track otherwise.
pub fn gauge_label(fill: Color, on_fill: bool) -> Style {
    let (text, background) = if on_fill {
        (Color::Black, fill)
    } else {
        (Color::White, GAUGE_TRACK)
    };
    Style::default()
        .fg(text)
        .bg(background)
        .add_modifier(Modifier::BOLD)
}

pub use crate::format::format_bytes;

pub fn format_rate(rate: Option<f64>) -> String {
    rate.map_or_else(|| "-".to_string(), crate::format::format_signed_rate)
}

/// Swap growing is a warning, swap coming back to RAM is good news, the rest is plain.
pub fn rate(bytes_per_second: Option<f64>) -> Style {
    match bytes_per_second {
        Some(rate) if rate >= NOTICEABLE_RATE_BYTES_PER_SEC => warning(),
        Some(rate) if rate <= -NOTICEABLE_RATE_BYTES_PER_SEC => success(),
        Some(_) => body(),
        None => dim(),
    }
}

/// How big a centred modal is.
#[derive(Debug, Clone, Copy)]
pub enum ModalSize {
    /// Share of the area on each axis, laid out by ratatui so rounding matches `Percentage`.
    Percent { width: u16, height: u16 },
    /// Fixed cells, shrunk to the area when it is smaller.
    Fixed { width: u16, height: u16 },
    /// Share of the area's width with a floor, fixed height. Not clamped to the area, so the
    /// modal keeps its size on a terminal smaller than the floor.
    WidthShare {
        percent: u16,
        min_width: u16,
        height: u16,
    },
}

pub fn centered_rect(area: Rect, size: ModalSize) -> Rect {
    match size {
        ModalSize::Percent { width, height } => {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage((100 - height) / 2),
                    Constraint::Percentage(height),
                    Constraint::Percentage((100 - height) / 2),
                ])
                .split(area);
            Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage((100 - width) / 2),
                    Constraint::Percentage(width),
                    Constraint::Percentage((100 - width) / 2),
                ])
                .split(rows[1])[1]
        }
        ModalSize::Fixed { width, height } => {
            let clamped_width = width.min(area.width);
            let clamped_height = height.min(area.height);
            let left = area.x + (area.width.saturating_sub(clamped_width)) / 2;
            let top = area.y + (area.height.saturating_sub(clamped_height)) / 2;
            Rect::new(left, top, clamped_width, clamped_height)
        }
        ModalSize::WidthShare {
            percent,
            min_width,
            height,
        } => {
            let share =
                u16::try_from(u32::from(area.width) * u32::from(percent) / 100).unwrap_or(u16::MAX);
            let width = share.max(min_width);
            let left = area.x + area.width.saturating_sub(width) / 2;
            let top = area.y + area.height.saturating_sub(height) / 2;
            Rect::new(left, top, width, height)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::idle(0.0, Color::Green)]
    #[case::just_below_warning(59.9, Color::Green)]
    #[case::warning(60.0, Color::Yellow)]
    #[case::just_below_critical(79.9, Color::Yellow)]
    #[case::critical(80.0, Color::Red)]
    #[case::full(100.0, Color::Red)]
    fn usage_color_follows_the_thresholds(#[case] percent: f32, #[case] expected: Color) {
        assert_eq!(usage_color(percent), expected);
    }

    const DETAIL: ModalSize = ModalSize::Percent {
        width: 70,
        height: 70,
    };
    const WIZARD: ModalSize = ModalSize::Fixed {
        width: 64,
        height: 18,
    };

    const CONFIRM: ModalSize = ModalSize::WidthShare {
        percent: 60,
        min_width: 40,
        height: 7,
    };

    #[rstest]
    #[case::share_above_the_floor(CONFIRM, Rect::new(10, 5, 100, 30), Rect::new(30, 16, 60, 7))]
    #[case::floor_on_a_narrow_area(CONFIRM, Rect::new(0, 5, 40, 0), Rect::new(0, 5, 40, 7))]
    #[case::wider_than_the_area(CONFIRM, Rect::new(0, 0, 30, 3), Rect::new(0, 0, 40, 7))]
    #[case::very_wide_area(CONFIRM, Rect::new(0, 0, 2000, 20), Rect::new(400, 6, 1200, 7))]
    fn width_share_modal_keeps_its_floor_and_never_clamps(
        #[case] size: ModalSize,
        #[case] area: Rect,
        #[case] expected: Rect,
    ) {
        assert_eq!(centered_rect(area, size), expected);
    }

    #[rstest]
    #[case::growing(Some(12.0 * 1024.0 * 1024.0), "+12 MiB/s")]
    #[case::shrinking(Some(-1024.0), "-1 KiB/s")]
    #[case::flat(Some(0.0), "0 B/s")]
    #[case::below_a_byte(Some(-0.4), "0 B/s")]
    #[case::unknown(None, "-")]
    fn format_rate_shows_sign_and_unit(#[case] rate: Option<f64>, #[case] expected: &str) {
        assert_eq!(format_rate(rate), expected);
    }

    #[test]
    fn format_bytes_uses_binary_units() {
        assert_eq!(format_bytes(1024 * 1024), "1 MiB");
    }

    #[rstest]
    #[case::percent_offset_area(DETAIL, Rect::new(10, 5, 120, 40), Rect::new(28, 11, 84, 28))]
    #[case::percent_large_area(DETAIL, Rect::new(0, 0, 200, 100), Rect::new(30, 15, 140, 70))]
    #[case::fixed_fits(WIZARD, Rect::new(0, 5, 120, 33), Rect::new(28, 12, 64, 18))]
    #[case::fixed_odd_margins(WIZARD, Rect::new(3, 2, 71, 25), Rect::new(6, 5, 64, 18))]
    #[case::fixed_clamped(WIZARD, Rect::new(0, 5, 40, 8), Rect::new(0, 5, 40, 8))]
    fn centered_rect_places_the_modal(
        #[case] size: ModalSize,
        #[case] area: Rect,
        #[case] expected: Rect,
    ) {
        assert_eq!(centered_rect(area, size), expected);
    }
}
