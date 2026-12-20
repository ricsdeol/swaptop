use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Padding, Paragraph, Row, Table, TableState, Wrap},
};

use crate::app::{AppState, Overlay};
use crate::platform::tuning::{Tunable, TunableReading, TunableSource};
use crate::platform::{SwapKind, TunableId};
use crate::ui::design;
use crate::ui::statusbar::Hint;

const SWAPTOP_CONF: &str = "/etc/sysctl.d/90-swaptop.conf";
const MISSING: &str = "-";
/// The table border, the header row and one row per setting.
const TABLE_HEIGHT: u16 = 11;
/// The table gives rows back, down to this, so the explanation keeps its room: two borders,
/// five lines of text and the action line.
const MIN_TABLE_HEIGHT: u16 = 5;
const DETAIL_MIN_HEIGHT: u16 = 8;
/// The boot-value warning is a sixth line of text.
const BOOT_WARNING_HEIGHT: u16 = 1;
const SETTING_WIDTH: u16 = 26;
const VALUE_WIDTH: u16 = 9;
const COLUMN_SPACING: u16 = 2;
/// Borders, the selection marker, three fixed columns and the spacing between the four columns.
const FIXED_WIDTH: u16 = 2 + 2 + SETTING_WIDTH + 2 * VALUE_WIDTH + 3 * COLUMN_SPACING;

pub fn hints(state: &AppState) -> &'static [Hint] {
    if matches!(state.overlay, Overlay::TuningEdit(_)) {
        &[("Enter", "apply"), ("Esc", "cancel")]
    } else {
        &[
            ("j/k", "navigate"),
            ("Enter", "change"),
            ("s", "save on boot"),
            ("u", "undo"),
        ]
    }
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let tunable = state.tuning.selected_tunable();
    let warning_height = if boot_value_differs(tunable, reading(state, tunable.id)) {
        BOOT_WARNING_HEIGHT
    } else {
        0
    };
    let table_height = area
        .height
        .saturating_sub(DETAIL_MIN_HEIGHT + warning_height)
        .clamp(MIN_TABLE_HEIGHT, TABLE_HEIGHT);
    let layout =
        Layout::vertical([Constraint::Length(table_height), Constraint::Min(0)]).split(area);
    render_table(frame, layout[0], state);
    render_detail(frame, layout[1], state);
}

fn reading(state: &AppState, id: TunableId) -> Option<&TunableReading> {
    state.tuning.snapshot()?.reading(id)
}

fn render_table(frame: &mut Frame, area: Rect, state: &AppState) {
    let header = Row::new(["Setting", "Current", "Default", "Persisted"].map(|title| {
        let cell = Cell::from(title).style(design::column_header());
        if title == "Setting" || title == "Persisted" {
            cell
        } else {
            Cell::from(Line::from(title).right_aligned()).style(design::column_header())
        }
    }));

    let persisted_width = usize::from(area.width.saturating_sub(FIXED_WIDTH));
    let rows: Vec<Row> = TunableId::ALL
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let tunable = id.tunable();
            let reading = reading(state, id);
            let current = reading.and_then(|reading| reading.current.as_deref());
            let persisted_label = reading
                .and_then(|reading| reading.persisted.as_ref())
                .map_or_else(
                    || MISSING.to_string(),
                    |persisted| fit_tail(&persisted.origin_label(), persisted_width),
                );

            let selected = index == state.tuning.selected;
            let current_style = match (current, state.tuning.is_changed(id)) {
                (None, _) => design::dim_in_row(selected),
                (Some(_), true) => design::warning_strong(),
                (Some(_), false) => design::strong(),
            };
            let persisted_style = if boot_value_differs(tunable, reading) {
                design::warning()
            } else {
                design::body()
            };

            let row = Row::new(vec![
                Cell::from(tunable.name),
                Cell::from(Line::from(current.unwrap_or(MISSING)).right_aligned())
                    .style(current_style),
                Cell::from(Line::from(tunable.default).right_aligned())
                    .style(design::dim_in_row(selected)),
                Cell::from(persisted_label).style(persisted_style),
            ]);
            if selected {
                row.style(design::selected_row())
            } else {
                row
            }
        })
        .collect();

    let widths = [
        Constraint::Length(SETTING_WIDTH),
        Constraint::Length(VALUE_WIDTH),
        Constraint::Length(VALUE_WIDTH),
        Constraint::Min(10),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(COLUMN_SPACING)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(design::dim())
                .title(Span::styled(" Kernel memory settings ", design::strong())),
        )
        .highlight_symbol("▶ ")
        .row_highlight_style(design::table_highlight());

    let mut table_state = TableState::default().with_selected(Some(state.tuning.selected));
    frame.render_stateful_widget(table, area, &mut table_state);
}

/// Cuts the start of a path that does not fit, so the file name stays readable.
fn fit_tail(text: &str, width: usize) -> String {
    let length = text.chars().count();
    if length <= width {
        return text.to_string();
    }
    let tail: String = text
        .chars()
        .skip(length - width.saturating_sub(1))
        .collect();
    format!("…{tail}")
}

/// A sysctl file that disagrees with the live value will change it at the next boot. The
/// kernel command line spells booleans differently from sysfs, so zswap is left out.
fn boot_value_differs(tunable: &Tunable, reading: Option<&TunableReading>) -> bool {
    let Some(reading) = reading else {
        return false;
    };
    match (&reading.current, &reading.persisted) {
        (Some(current), Some(persisted)) if tunable.source == TunableSource::Sysctl => {
            *current != persisted.value
        }
        _ => false,
    }
}

fn render_detail(frame: &mut Frame, area: Rect, state: &AppState) {
    let tunable = state.tuning.selected_tunable();
    let title = tunable.range.map_or_else(
        || format!(" {} (read-only) ", tunable.name),
        |range| format!(" {} ({range}) ", tunable.name),
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(design::dim())
        .padding(Padding::horizontal(1))
        .title(Span::styled(title, design::strong()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let layout = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(inner);
    frame.render_widget(
        Paragraph::new(explanation_lines(state, tunable)).wrap(Wrap { trim: true }),
        layout[0],
    );
    frame.render_widget(Paragraph::new(action_line(state, tunable)), layout[1]);
}

fn explanation_lines(state: &AppState, tunable: &Tunable) -> Vec<Line<'static>> {
    let has_zram = state
        .devices
        .iter()
        .any(|device| device.active && device.kind == SwapKind::Zram);
    let (summary, note) = tunable.explanation(has_zram);

    let mut lines = vec![Line::styled(summary, design::body())];
    if !note.is_empty() {
        lines.push(Line::styled(note, design::highlight()));
    }
    let reading = reading(state, tunable.id);
    if boot_value_differs(tunable, reading)
        && let Some(persisted) = reading.and_then(|reading| reading.persisted.as_ref())
    {
        lines.push(Line::styled(
            format!(
                "At the next boot this becomes {} ({}).",
                persisted.value,
                persisted.origin_label()
            ),
            design::warning(),
        ));
    }
    lines
}

fn action_line(state: &AppState, tunable: &Tunable) -> Line<'static> {
    if let Overlay::TuningEdit(text) = &state.overlay {
        return Line::from(vec![
            Span::styled("Change: ", design::dim()),
            Span::styled(format!("[{text}_]"), design::strong()),
            Span::styled(
                format!("  applies now; s then saves it to {SWAPTOP_CONF}"),
                design::dim(),
            ),
        ]);
    }
    if tunable.range.is_none() {
        return Line::styled(
            format!(
                "Read-only: set {}=<value> on the kernel command line",
                tunable.name
            ),
            design::dim(),
        );
    }
    if !state.is_root {
        return Line::styled(
            "Read-only: run as root (sudo swaptop) to change settings",
            design::dim(),
        );
    }
    match state.tuning.changed_count() {
        0 => Line::default(),
        count => Line::styled(
            format!("{count} changed this session, u restores the old values"),
            design::warning(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[rstest::rstest]
    #[case::fits("/etc/sysctl.conf", 26, "/etc/sysctl.conf")]
    #[case::exact("/etc/sysctl.d/99-zram.conf", 26, "/etc/sysctl.d/99-zram.conf")]
    #[case::keeps_the_file_name(
        "/etc/sysctl.d/99-swappiness.conf",
        26,
        "…sctl.d/99-swappiness.conf"
    )]
    #[case::no_room("/etc/sysctl.conf", 0, "…")]
    fn fit_tail_keeps_the_end_of_a_long_path(
        #[case] text: &str,
        #[case] width: usize,
        #[case] expected: &str,
    ) {
        assert_eq!(fit_tail(text, width), expected);
    }

    #[test]
    fn the_table_height_fits_every_setting() {
        assert_eq!(usize::from(TABLE_HEIGHT), TunableId::ALL.len() + 3);
    }
}
