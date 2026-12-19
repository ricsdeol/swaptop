use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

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

/// How big a centred modal is.
#[derive(Debug, Clone, Copy)]
pub enum ModalSize {
    /// Share of the area on each axis, laid out by ratatui so rounding matches `Percentage`.
    Percent { width: u16, height: u16 },
    /// Fixed cells, shrunk to the area when it is smaller.
    Fixed { width: u16, height: u16 },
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
