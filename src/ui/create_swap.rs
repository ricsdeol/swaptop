use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::create_swap::{CreateSwapField, CreateSwapModal, CreateSwapMode};
use crate::platform::StepStatus;

pub fn render(frame: &mut Frame, area: Rect, modal: &CreateSwapModal) {
    let modal_rect = centered_rect(area, 64, 18);
    frame.render_widget(Clear, modal_rect);

    match &modal.mode {
        CreateSwapMode::Form { focused_field } => {
            render_form(frame, modal_rect, modal, *focused_field);
        }
        CreateSwapMode::Progress { steps, request } => {
            render_progress(frame, modal_rect, &request.path, steps);
        }
        CreateSwapMode::ConfirmActivateOnly {
            path, size_bytes, ..
        } => {
            render_confirm_activate(frame, modal_rect, path, *size_bytes);
        }
    }
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let clamped_width = width.min(area.width);
    let clamped_height = height.min(area.height);
    let left = area.x + (area.width.saturating_sub(clamped_width)) / 2;
    let top = area.y + (area.height.saturating_sub(clamped_height)) / 2;
    Rect::new(left, top, clamped_width, clamped_height)
}

fn render_form(frame: &mut Frame, area: Rect, modal: &CreateSwapModal, focused: CreateSwapField) {
    let block = Block::default()
        .title(Span::styled(
            " New Swap File ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Path
            Constraint::Length(1), // Size + unit
            Constraint::Length(1), // Priority
            Constraint::Length(1), // Activate
            Constraint::Length(1), // spacer
            Constraint::Length(1), // Submit
            Constraint::Length(1), // spacer
            Constraint::Length(1), // validation error or hint
            Constraint::Min(0),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(field_line(
            "Path:    ",
            modal.path_input.value(),
            focused == CreateSwapField::Path,
        )),
        rows[0],
    );
    let size_line = Line::from(vec![
        label_span("Size:    "),
        Span::raw(" "),
        value_span(modal.size_input.value(), focused == CreateSwapField::Size),
        Span::raw(" "),
        unit_span(
            modal.size_unit.label(),
            focused == CreateSwapField::SizeUnit,
        ),
    ]);
    frame.render_widget(Paragraph::new(size_line), rows[1]);
    frame.render_widget(
        Paragraph::new(field_line(
            "Priority:",
            modal.priority_input.value(),
            focused == CreateSwapField::Priority,
        )),
        rows[2],
    );

    let checkbox = if modal.activate_after { "[x]" } else { "[ ]" };
    let activate_line = Line::from(vec![
        label_span("Activate:"),
        Span::raw(" "),
        Span::styled(
            format!("{checkbox} activate after create"),
            if focused == CreateSwapField::ActivateAfter {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            },
        ),
    ]);
    frame.render_widget(Paragraph::new(activate_line), rows[3]);

    let submit_label = if focused == CreateSwapField::Submit {
        Span::styled(
            " ▶ [  Create  ] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("   [  Create  ] ", Style::default().fg(Color::White))
    };
    frame.render_widget(Paragraph::new(Line::from(submit_label)), rows[5]);

    let hint_or_error = if let Some(error) = &modal.validation_error {
        Line::from(Span::styled(
            format!("  {error}"),
            Style::default().fg(Color::Red),
        ))
    } else {
        Line::from(Span::styled(
            "  ↑/↓ navigate · Space toggle · Enter submit · Esc cancel",
            Style::default().fg(Color::DarkGray),
        ))
    };
    frame.render_widget(Paragraph::new(hint_or_error), rows[7]);

    // Place the real terminal cursor on the focused text field.
    let cursor_input: Option<(&tui_input::Input, u16)> = match focused {
        CreateSwapField::Path => Some((&modal.path_input, rows[0].y)),
        CreateSwapField::Size => Some((&modal.size_input, rows[1].y)),
        CreateSwapField::Priority => Some((&modal.priority_input, rows[2].y)),
        _ => None,
    };
    if let Some((input, row_y)) = cursor_input {
        // label is 9 chars + 1 space = 10, then "[" bracket = 1, then visual cursor offset
        let label_width = 9_u16 + 1; // label + space
        let bracket = 1_u16; // opening "["
        // Clamp to the visible field width (30 chars) so the cursor stays inside the "[]" span.
        let visual_col = cursor_column(input).min(30);
        let cursor_x = inner.x + label_width + bracket + visual_col;
        frame.set_cursor_position((cursor_x, row_y));
    }

    // Render autocomplete popup if completions are showing.
    if !modal.completions.is_empty() {
        // Anchor = the Path value span area (row 0), offset for label+space+bracket
        let popup_anchor = Rect::new(inner.x + 10, rows[0].y, 32, 1);
        render_completions_popup(
            frame,
            popup_anchor,
            &modal.completions,
            modal.completion_sel,
        );
    }
}

fn field_line<'a>(label: &'a str, value: &'a str, focused: bool) -> Line<'a> {
    Line::from(vec![
        label_span(label),
        Span::raw(" "),
        value_span(value, focused),
    ])
}

fn label_span(text: &str) -> Span<'_> {
    Span::styled(text.to_string(), Style::default().fg(Color::DarkGray))
}

fn value_span<'a>(text: &'a str, focused: bool) -> Span<'a> {
    let style = if focused {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    let padded = format!("[{:<30}]", text);
    Span::styled(padded, style)
}

fn unit_span(text: &str, focused: bool) -> Span<'_> {
    let style = if focused {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    Span::styled(format!(" {text} "), style)
}

fn render_progress(
    frame: &mut Frame,
    area: Rect,
    path: &std::path::Path,
    steps: &[crate::create_swap::CreateSwapStep],
) {
    let title = format!(" Creating {} ", path.display());
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines: Vec<Line> = steps
        .iter()
        .map(|step| {
            let (icon, color) = match &step.status {
                StepStatus::Pending => ("·", Color::DarkGray),
                StepStatus::Running => ("⏳", Color::Yellow),
                StepStatus::Done => ("✓", Color::Green),
                StepStatus::Error(_) => ("✗", Color::Red),
            };
            let mut spans = vec![
                Span::raw("  "),
                Span::styled(icon.to_string(), Style::default().fg(color)),
                Span::raw("  "),
                Span::styled(step.id.label(), Style::default().fg(Color::White)),
            ];
            if let StepStatus::Error(msg) = &step.status {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(msg.clone(), Style::default().fg(Color::Red)));
            }
            Line::from(spans)
        })
        .collect();

    let has_error = steps
        .iter()
        .any(|step| matches!(step.status, StepStatus::Error(_)));
    let footer = if has_error {
        Line::from(Span::styled(
            "  Esc return to form",
            Style::default().fg(Color::DarkGray),
        ))
    } else {
        Line::from(Span::styled(
            "  Esc cancel (before file write)",
            Style::default().fg(Color::DarkGray),
        ))
    };

    let mut full = lines;
    full.push(Line::from(""));
    full.push(footer);

    frame.render_widget(Paragraph::new(full), inner);
}

fn render_confirm_activate(frame: &mut Frame, area: Rect, path: &std::path::Path, size_bytes: u64) {
    let block = Block::default()
        .title(Span::styled(
            " Already a swap file ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let pretty_size = human_bytes::human_bytes(size_bytes as f64);
    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", path.display()),
            Style::default().fg(Color::White),
        )),
        Line::from(Span::styled(
            format!("  already contains a {pretty_size} swap area."),
            Style::default().fg(Color::DarkGray),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                " c ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" activate    ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                " Esc ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" cancel", Style::default().fg(Color::DarkGray)),
        ]),
    ];
    frame.render_widget(Paragraph::new(text), inner);
}

fn render_completions_popup(
    frame: &mut Frame,
    anchor: Rect,
    completions: &[String],
    selected_index: Option<usize>,
) {
    if completions.is_empty() {
        return;
    }
    const MAX_VISIBLE: u16 = 6;
    let visible =
        u16::try_from(completions.len()).map_or(MAX_VISIBLE, |count| count.min(MAX_VISIBLE));
    let popup_width = 32_u16; // matches value span width
    let popup_height = visible + 2; // +2 for border
    let popup_x = anchor.x;
    let popup_y = anchor.y + 1; // directly below the path row
    let popup_rect = Rect::new(popup_x, popup_y, popup_width, popup_height);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));

    let items: Vec<Line> = completions
        .iter()
        .take(usize::from(visible))
        .enumerate()
        .map(|(index, path)| {
            let style = if Some(index) == selected_index {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            let inside_borders = usize::from(popup_width.saturating_sub(2));
            Line::styled(truncate_tail(path, inside_borders), style)
        })
        .collect();

    frame.render_widget(Clear, popup_rect);
    frame.render_widget(Paragraph::new(items).block(block), popup_rect);
}

/// Keeps the end of `path`, where the file name is, prefixed by `..` when it was cut.
fn truncate_tail(path: &str, max_chars: usize) -> String {
    const MARKER: &str = "..";
    let char_count = path.chars().count();
    if char_count <= max_chars {
        return path.to_string();
    }
    let marker = if max_chars > MARKER.len() { MARKER } else { "" };
    let kept_chars = max_chars - marker.len();
    let tail: String = path.chars().skip(char_count - kept_chars).collect();
    format!("{marker}{tail}")
}

fn cursor_column(input: &tui_input::Input) -> u16 {
    u16::try_from(input.visual_cursor()).unwrap_or(u16::MAX)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use ratatui::layout::Rect;
    use rstest::rstest;

    fn input_with_cursor(value: &str, cursor: usize) -> tui_input::Input {
        tui_input::Input::new(value.to_string()).with_cursor(cursor)
    }

    #[rstest]
    #[case("/var/swap", 0, 0)]
    #[case("/var/swap", 4, 4)]
    #[case("/var/swap", 9, 9)]
    #[case("", 0, 0)]
    #[case("éé", 0, 0)]
    #[case("éé", 1, 1)]
    #[case("éé", 2, 2)]
    #[case("/home/rené/swap", 11, 11)]
    fn cursor_column_counts_characters_not_bytes(
        #[case] value: &str,
        #[case] cursor: usize,
        #[case] expected_column: u16,
    ) {
        assert_eq!(
            cursor_column(&input_with_cursor(value, cursor)),
            expected_column
        );
    }

    proptest! {
        #[test]
        fn cursor_column_never_panics(value in ".*", cursor in 0_usize..64) {
            let _ = cursor_column(&input_with_cursor(&value, cursor));
        }
    }

    #[test]
    fn centered_rect_stays_within_bounds() {
        let area = Rect::new(0, 0, 100, 40);
        let rect = centered_rect(area, 60, 20);
        assert_eq!(rect.width, 60);
        assert_eq!(rect.height, 20);
        assert!(rect.x + rect.width <= area.x + area.width);
        assert!(rect.y + rect.height <= area.y + area.height);
    }

    #[test]
    fn centered_rect_clamps_when_area_smaller_than_requested() {
        let area = Rect::new(0, 0, 30, 10);
        let rect = centered_rect(area, 60, 20);
        assert_eq!(rect.width, 30);
        assert_eq!(rect.height, 10);
    }

    #[rstest]
    #[case::long_ascii(
        "/very/long/path/that/exceeds/thirty/characters/swapfile",
        30,
        "..s/thirty/characters/swapfile"
    )]
    #[case::non_ascii(
        "/home/rénata/swap/fichier-échange-très-long-nom",
        30,
        "..ichier-échange-très-long-nom"
    )]
    #[case::short_is_kept("/swapfile", 30, "/swapfile")]
    #[case::exact_fit_is_kept("/swap", 5, "/swap")]
    #[case::no_room_for_the_marker("/swapfile", 2, "le")]
    #[case::zero_width("/swapfile", 0, "")]
    fn truncate_tail_keeps_the_end_of_the_path(
        #[case] path: &str,
        #[case] max_chars: usize,
        #[case] expected: &str,
    ) {
        assert_eq!(truncate_tail(path, max_chars), expected);
    }

    proptest! {
        #[test]
        fn truncate_tail_never_exceeds_max_chars(path in ".*", max_chars in 0_usize..40) {
            prop_assert!(truncate_tail(&path, max_chars).chars().count() <= max_chars);
        }
    }
}
