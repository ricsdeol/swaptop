use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState},
};

use crate::actions::{DeviceOpRequest, OpStatus};
use crate::app::{AppState, ConfirmOffDelete};
use crate::ui::design;
use crate::ui::statusbar::Hint;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let layout = build_layout(area, !state.capabilities.can_swap_on);
    render_table(frame, layout[0], state);
    if !state.capabilities.can_swap_on {
        let warning = Paragraph::new(Span::styled(
            "  Managed by dynamic_pager — control unavailable",
            design::warning(),
        ));
        frame.render_widget(warning, layout[1]);
    }
}

pub fn hints() -> &'static [Hint] {
    &[
        ("a", "activate"),
        ("d", "deactivate"),
        ("r", "reset"),
        ("n", "new swap"),
        ("j/k", "navigate"),
    ]
}

fn build_layout(area: Rect, show_warning: bool) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),                          // [0] device list
            Constraint::Length(u16::from(show_warning)), // [1] platform warning
        ])
        .split(area)
}

fn column_header() -> Row<'static> {
    Row::new(
        ["Path", "Type", "Total", "Used", "%", "Pri", "Status"]
            .map(|title| Cell::from(title).style(design::column_header())),
    )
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
        .header(column_header())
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
    fn the_table_fills_the_area_without_a_warning() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, false);
        assert_eq!(layout[0], area);
        assert_eq!(layout[1].height, 0);
    }

    #[test]
    fn the_warning_takes_one_line_at_the_bottom() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, true);
        assert_eq!(layout[0].height, 39);
        assert_eq!(layout[1].height, 1);
        assert_eq!(layout[1].y, area.height - 1);
    }

    #[test]
    fn layout_stable_on_minimal_terminal() {
        let layout = build_layout(Rect::new(0, 0, 40, 1), true);
        assert_eq!(layout[0].height, 0);
        assert_eq!(layout[1].height, 1);
    }
}
