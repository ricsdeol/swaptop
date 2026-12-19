use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState},
};

use crate::actions::{DeviceOpKind, OpStatus};
use crate::app::AppState;
use crate::ui::design;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let layout = build_layout(area);
    render_header(frame, layout[0]);
    render_table(frame, layout[1], state);
    render_footer(frame, layout[2], state);

    if state.confirm_action.is_some() {
        render_modal(frame, area, state);
    }

    if state.confirm_off_delete.is_some() {
        render_off_delete_modal(frame, area, state);
    }

    if state.create_swap_modal.is_some() {
        crate::ui::create_swap::render(frame, area, state);
    }
}

fn build_layout(area: Rect) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // [0] header row
            Constraint::Min(0),    // [1] device list
            Constraint::Length(2), // [2] footer hints
        ])
        .spacing(design::INNER_GAP)
        .split(area)
}

fn render_header(frame: &mut Frame, area: Rect) {
    let header = Row::new(vec![
        Cell::from("Path").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Type").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Total").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Used").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("%").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Pri").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
        Cell::from("Status").style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    let header_table = Table::new(vec![header], column_widths()).block(Block::default());
    frame.render_widget(header_table, area);
}

fn render_table(frame: &mut Frame, area: Rect, state: &AppState) {
    let rows: Vec<Row> = state
        .devices
        .iter()
        .enumerate()
        .map(|(index, device)| {
            let status_cell = status_cell(device, state);
            let percent = if device.total > 0 {
                device.used as f64 / device.total as f64 * 100.0
            } else {
                0.0
            };

            let row = Row::new(vec![
                Cell::from(device.path.to_string_lossy().to_string()),
                Cell::from(device.kind.to_string()),
                Cell::from(human_bytes::human_bytes(device.total as f64)),
                Cell::from(human_bytes::human_bytes(device.used as f64)),
                Cell::from(format!("{percent:.0}%")),
                Cell::from(format!("{}", device.priority)),
                status_cell,
            ]);

            if index == state.selected_dev {
                row.style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(rows, column_widths())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(Span::styled(
                    " Swap Devices ",
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                )),
        )
        .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));

    let mut table_state = TableState::default().with_selected(Some(state.selected_dev));
    frame.render_stateful_widget(table, area, &mut table_state);
}

fn status_cell<'a>(device: &crate::platform::SwapDevice, state: &AppState) -> Cell<'a> {
    if let Some(device_op) = state
        .device_op
        .as_ref()
        .filter(|device_op| device_op.path == device.path)
    {
        return match &device_op.status {
            OpStatus::Running => {
                let elapsed = state
                    .device_op_started
                    .map(|started_at| started_at.elapsed().as_secs())
                    .unwrap_or(0);
                Cell::from(format!("⏳ {elapsed}s")).style(Style::default().fg(Color::Yellow))
            }
            OpStatus::Done => Cell::from("✓ OK").style(Style::default().fg(Color::Green)),
            OpStatus::Error(_) => Cell::from("✗ ERROR").style(Style::default().fg(Color::Red)),
        };
    }
    if device.active {
        Cell::from("ACTIVE").style(Style::default().fg(Color::Green))
    } else {
        Cell::from("INACTIVE").style(Style::default().fg(Color::DarkGray))
    }
}

fn column_widths() -> Vec<Constraint> {
    vec![
        Constraint::Min(20),    // Path
        Constraint::Length(10), // Type
        Constraint::Length(9),  // Total
        Constraint::Length(9),  // Used
        Constraint::Length(5),  // %
        Constraint::Length(5),  // Pri
        Constraint::Length(10), // Status
    ]
}

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let hint_line = Line::from(vec![
        key_span("a"),
        desc_span(" activate  "),
        key_span("d"),
        desc_span(" deactivate  "),
        key_span("r"),
        desc_span(" reset  "),
        key_span("n"),
        desc_span(" new swap  "),
        key_span("j/k"),
        desc_span(" navigate"),
    ]);

    let warning_line = if !state.capabilities.can_swap_on {
        Line::from(Span::styled(
            "  Managed by dynamic_pager — control unavailable",
            Style::default().fg(Color::Yellow),
        ))
    } else {
        Line::from("")
    };

    frame.render_widget(Paragraph::new(vec![hint_line, warning_line]), area);
}

fn key_span(key: &str) -> Span<'static> {
    Span::styled(
        format!(" {key} "),
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )
}

fn desc_span(description: &str) -> Span<'static> {
    Span::styled(
        description.to_string(),
        Style::default().fg(Color::DarkGray),
    )
}

fn render_modal(frame: &mut Frame, area: Rect, state: &AppState) {
    let Some(kind) = &state.confirm_action else {
        return;
    };

    let modal_width = (area.width * 60 / 100).max(40);
    let modal_height = 7u16;
    let modal_x = area.x + (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = area.y + (area.height.saturating_sub(modal_height)) / 2;
    let modal_rect = Rect::new(modal_x, modal_y, modal_width, modal_height);

    let op_label = match kind {
        DeviceOpKind::On => "Activate",
        DeviceOpKind::Off => "Deactivate",
        DeviceOpKind::OffAndDelete => "Deactivate & Delete",
        DeviceOpKind::DeleteOnly => "Delete File",
        DeviceOpKind::Reset => "Reset",
    };

    let dev_path = state
        .devices
        .get(state.selected_dev)
        .map(|device| device.path.to_string_lossy().to_string())
        .unwrap_or_default();

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {op_label} {dev_path}?"),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            key_span("c"),
            desc_span(" confirm    "),
            key_span("Esc"),
            desc_span(" cancel"),
        ]),
        Line::from(""),
    ];

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .title(Span::styled(
                    " Confirm ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow)),
        ),
        modal_rect,
    );
}

fn render_off_delete_modal(frame: &mut Frame, area: Rect, state: &AppState) {
    let Some(modal) = &state.confirm_off_delete else {
        return;
    };

    let modal_width = (area.width * 60 / 100).max(48);
    let modal_height = 9_u16;
    let modal_x = area.x + (area.width.saturating_sub(modal_width)) / 2;
    let modal_y = area.y + (area.height.saturating_sub(modal_height)) / 2;
    let modal_rect = Rect::new(modal_x, modal_y, modal_width, modal_height);

    let border_color = if modal.delete_file {
        Color::Red
    } else {
        Color::Yellow
    };

    let checkbox = if modal.delete_file { "[x]" } else { "[ ]" };
    let checkbox_style = if modal.delete_file {
        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", modal.path.display()),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "  This will deactivate the swap area.",
            Style::default().fg(Color::DarkGray),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{checkbox} also delete file (cannot be undone)"),
                checkbox_style,
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            key_span("Space"),
            desc_span(" toggle    "),
            key_span("c"),
            desc_span(" confirm    "),
            key_span("Esc"),
            desc_span(" cancel"),
        ]),
    ];

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .title(Span::styled(
                    " Deactivate Swap File ",
                    Style::default()
                        .fg(border_color)
                        .add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(border_color)),
        ),
        modal_rect,
    );
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::build_layout;
    use crate::ui::design::INNER_GAP;
    use ratatui::layout::Rect;

    #[test]
    fn header_row_starts_at_top_and_is_one_line() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area);
        assert_eq!(layout[0].y, 0);
        assert_eq!(layout[0].height, 1);
    }

    #[test]
    fn footer_is_two_lines_at_bottom() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area);
        assert_eq!(layout[2].height, 2);
        assert_eq!(layout[2].y, area.height - 2);
    }

    #[test]
    fn all_sections_span_full_width() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area);
        for rect in layout.iter() {
            assert_eq!(rect.x, 0);
            assert_eq!(rect.width, 120);
        }
    }

    #[test]
    fn layout_stable_on_minimal_terminal() {
        // minimum: 1 (header) + INNER_GAP(1) + 0 (list Min) + INNER_GAP(1) + 2 (footer) = 5
        let area = Rect::new(0, 0, 40, 5);
        let layout = build_layout(area);
        assert_eq!(layout[1].height, 0);
        // suppress unused import lint for INNER_GAP used in the comment assertion above
        let _ = INNER_GAP;
    }
}
