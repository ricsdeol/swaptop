use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState},
};

use crate::actions::{DeviceOpRequest, OpStatus};
use crate::app::{AppState, ConfirmOffDelete};
use crate::ui::design;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let layout = build_layout(area);
    render_header(frame, layout[0]);
    render_table(frame, layout[1], state);
    render_footer(frame, layout[2], state);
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
        Cell::from("Path").style(design::column_header()),
        Cell::from("Type").style(design::column_header()),
        Cell::from("Total").style(design::column_header()),
        Cell::from("Used").style(design::column_header()),
        Cell::from("%").style(design::column_header()),
        Cell::from("Pri").style(design::column_header()),
        Cell::from("Status").style(design::column_header()),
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
                Cell::from(design::format_bytes(device.total)),
                Cell::from(design::format_bytes(device.used)),
                Cell::from(format!("{percent:.0}%")),
                Cell::from(format!("{}", device.priority)),
                status_cell,
            ]);

            if index == state.selected_device {
                row.style(design::selected_row())
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(rows, column_widths())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(design::dim())
                .title(Span::styled(" Swap Devices ", design::strong())),
        )
        .row_highlight_style(design::table_highlight());

    let mut table_state = TableState::default().with_selected(Some(state.selected_device));
    frame.render_stateful_widget(table, area, &mut table_state);
}

fn status_cell<'a>(device: &crate::platform::SwapDevice, state: &AppState) -> Cell<'a> {
    if let Some(running) = state
        .device_op
        .as_ref()
        .filter(|running| running.operation.path == device.path)
    {
        return match &running.operation.status {
            OpStatus::Running => {
                let elapsed = running.started.elapsed().as_secs();
                Cell::from(format!("⏳ {elapsed}s")).style(design::warning())
            }
            OpStatus::Done => Cell::from("✓ OK").style(design::success()),
            OpStatus::Error(_) => Cell::from("✗ ERROR").style(design::danger()),
        };
    }
    if device.active {
        Cell::from("ACTIVE").style(design::success())
    } else {
        Cell::from("INACTIVE").style(design::dim())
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
        design::key_span("a"),
        design::description_span(" activate  "),
        design::key_span("d"),
        design::description_span(" deactivate  "),
        design::key_span("r"),
        design::description_span(" reset  "),
        design::key_span("n"),
        design::description_span(" new swap  "),
        design::key_span("j/k"),
        design::description_span(" navigate"),
    ]);

    let warning_line = if !state.capabilities.can_swap_on {
        Line::from(Span::styled(
            "  Managed by dynamic_pager — control unavailable",
            design::warning(),
        ))
    } else {
        Line::from("")
    };

    frame.render_widget(Paragraph::new(vec![hint_line, warning_line]), area);
}

const CONFIRM_WIDTH_PERCENT: u16 = 60;
const CONFIRM_MIN_WIDTH: u16 = 40;
const CONFIRM_HEIGHT: u16 = 7;
const OFF_DELETE_MIN_WIDTH: u16 = 48;
const OFF_DELETE_HEIGHT: u16 = 9;

pub fn render_confirm(frame: &mut Frame, area: Rect, pending: &DeviceOpRequest) {
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::WidthShare {
            percent: CONFIRM_WIDTH_PERCENT,
            min_width: CONFIRM_MIN_WIDTH,
            height: CONFIRM_HEIGHT,
        },
    );

    let device_op_label = pending.kind.confirmation_label();

    let device_path = pending.path.to_string_lossy();

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {device_op_label} {device_path}?"),
            design::strong(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            design::key_span("c"),
            design::description_span(" confirm    "),
            design::key_span("Esc"),
            design::description_span(" cancel"),
        ]),
        Line::from(""),
    ];

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .title(Span::styled(" Confirm ", design::warning_strong()))
                .borders(Borders::ALL)
                .border_style(design::warning()),
        ),
        modal_rect,
    );
}

pub fn render_off_delete_confirm(frame: &mut Frame, area: Rect, modal: &ConfirmOffDelete) {
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::WidthShare {
            percent: CONFIRM_WIDTH_PERCENT,
            min_width: OFF_DELETE_MIN_WIDTH,
            height: OFF_DELETE_HEIGHT,
        },
    );

    let (title_style, border_style) = if modal.delete_file {
        (design::danger_strong(), design::danger())
    } else {
        (design::warning_strong(), design::warning())
    };

    let checkbox = if modal.delete_file { "[x]" } else { "[ ]" };
    let checkbox_style = if modal.delete_file {
        design::danger_strong()
    } else {
        design::body()
    };

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", modal.path.display()),
            design::strong(),
        )),
        Line::from(Span::styled(
            "  This will deactivate the swap area.",
            design::dim(),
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
            design::key_span("Space"),
            design::description_span(" toggle    "),
            design::key_span("c"),
            design::description_span(" confirm    "),
            design::key_span("Esc"),
            design::description_span(" cancel"),
        ]),
    ];

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .title(Span::styled(" Deactivate Swap File ", title_style))
                .borders(Borders::ALL)
                .border_style(border_style),
        ),
        modal_rect,
    );
}

#[cfg(test)]
mod tests {
    use super::build_layout;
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
    fn layout_stable_on_minimal_terminal() {
        // minimum: 1 (header) + INNER_GAP(1) + 0 (list Min) + INNER_GAP(1) + 2 (footer) = 5
        let area = Rect::new(0, 0, 40, 5);
        let layout = build_layout(area);
        assert_eq!(layout[1].height, 0);
    }
}
