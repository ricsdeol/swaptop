use std::ops::Range;

use human_bytes::human_bytes;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState},
};

use crate::actions::{SortColumn, SortDirection};
use crate::app::{AppState, Overlay};
use crate::ui::design;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let filter_mode = matches!(state.overlay, Overlay::Filter);
    let layout = build_layout(area, filter_mode);

    if filter_mode {
        render_filter_bar(frame, layout[0], state);
    }

    let table_area = layout[1];
    let render_area = if !state.capabilities.has_per_process {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(0)])
            .split(table_area);
        render_platform_banner(frame, parts[0]);
        parts[1]
    } else {
        table_area
    };

    render_table(frame, render_area, state);
    render_footer(frame, layout[2], state);
}

fn build_layout(area: Rect, filter_mode: bool) -> std::rc::Rc<[Rect]> {
    let filter_height = if filter_mode { 3 } else { 0 };
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(filter_height), // [0] filter bar
            Constraint::Min(0),                // [1] table
            Constraint::Length(1),             // [2] footer / hint bar
        ])
        .split(area)
}

fn render_filter_bar(frame: &mut Frame, area: Rect, state: &AppState) {
    let text = format!(" {}_", state.filter_text());
    let paragraph = Paragraph::new(text)
        .block(
            Block::default()
                .title(" Filter ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .style(Style::default().fg(Color::White));
    frame.render_widget(paragraph, area);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    let hint_line = if matches!(state.overlay, Overlay::Filter) {
        Line::from(vec![
            design::key_span("Enter/Esc"),
            design::description_span(" exit filter  "),
            design::key_span("Backspace"),
            design::description_span(" delete char"),
        ])
    } else {
        Line::from(vec![
            design::key_span("j/k"),
            design::description_span(" navigate  "),
            design::key_span("s"),
            design::description_span(" sort  "),
            design::key_span("/"),
            design::description_span(" filter  "),
            design::key_span("Enter"),
            design::description_span(" details"),
        ])
    };

    frame.render_widget(Paragraph::new(hint_line), area);
}

fn render_platform_banner(frame: &mut Frame, area: Rect) {
    let paragraph = Paragraph::new(Span::styled(
        "  Swap usage per process is not available on this platform",
        Style::default().fg(Color::Yellow),
    ));
    frame.render_widget(paragraph, area);
}

fn render_table(frame: &mut Frame, area: Rect, state: &AppState) {
    let has_per_process = state.capabilities.has_per_process;

    let visible_count = state.filtered_len();

    if visible_count == 0 {
        let paragraph = Paragraph::new("  No processes found").style(design::dim());
        frame.render_widget(paragraph, area);
        return;
    }

    let header = Row::new(vec![
        header_cell("PID", &SortColumn::Pid, state),
        header_cell("Name", &SortColumn::Name, state),
        header_cell("User", &SortColumn::User, state),
        header_cell("RSS", &SortColumn::Rss, state),
        header_cell("Swap", &SortColumn::Swap, state),
        header_cell("CPU%", &SortColumn::Cpu, state),
    ])
    .style(design::accent())
    .height(1);

    let selected = state.selected_row.min(visible_count - 1);
    let window = scroll_window(selected, table_row_capacity(area), visible_count);

    let rows: Vec<Row> = state
        .visible_processes()
        .enumerate()
        .skip(window.start)
        .take(window.len())
        .map(|(row_index, process)| {
            let is_selected = row_index == selected;
            let swap_cell = if has_per_process {
                Cell::from(format!("{:>10}", human_bytes(process.swap as f64)))
            } else {
                Cell::from(format!("{:>10}", "—")).style(design::dim())
            };

            let name_cell = if let Some(ref exe) = process.exe_path {
                let path_color = if is_selected {
                    Color::Gray
                } else {
                    Color::DarkGray
                };
                Cell::from(Text::from(Line::from(vec![
                    Span::raw(&process.name),
                    Span::raw(" "),
                    Span::styled(exe, Style::default().fg(path_color)),
                ])))
            } else {
                Cell::from(process.name.clone())
            };

            Row::new(vec![
                Cell::from(format!("{:>6}", process.pid)),
                name_cell,
                Cell::from(process.user.clone()),
                Cell::from(format!("{:>10}", human_bytes(process.rss as f64))),
                swap_cell,
                Cell::from(format!("{:>5.1}%", process.cpu_percent)),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(7),
        Constraint::Min(20),
        Constraint::Length(12),
        Constraint::Length(11),
        Constraint::Length(11),
        Constraint::Length(7),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(design::dim()),
        )
        .row_highlight_style(design::selected_row());

    let mut table_state = TableState::default();
    if window.contains(&selected) {
        table_state.select(Some(selected - window.start));
    }
    frame.render_stateful_widget(table, area, &mut table_state);
}

/// Rows left for processes once the table's border and header are drawn.
fn table_row_capacity(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(3))
}

/// The slice of `total` rows that fits in `capacity` lines, scrolled the way a fresh
/// `TableState` scrolls: from the top until the selection reaches the last line.
fn scroll_window(selected: usize, capacity: usize, total: usize) -> Range<usize> {
    let selected = selected.min(total.saturating_sub(1));
    let start = selected
        .saturating_add(1)
        .saturating_sub(capacity)
        .min(total);
    let end = start.saturating_add(capacity).min(total);
    start..end
}

fn header_cell<'a>(label: &'a str, column: &SortColumn, state: &AppState) -> Cell<'a> {
    let indicator = if column == &state.sort_column {
        if state.sort_direction == SortDirection::Desc {
            " ▾"
        } else {
            " ▲"
        }
    } else {
        ""
    };
    Cell::from(format!("{label}{indicator}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::Tab;
    use crate::app::test_helpers::{make_caps, make_process, make_snapshot};
    use proptest::prelude::*;
    use ratatui::layout::Rect;
    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};
    use rstest::rstest;

    #[rstest]
    #[case::top(0, 10, 100, 0..10)]
    #[case::last_line_before_scrolling(9, 10, 100, 0..10)]
    #[case::first_scroll(10, 10, 100, 1..11)]
    #[case::middle(57, 10, 100, 48..58)]
    #[case::bottom(99, 10, 100, 90..100)]
    #[case::fewer_rows_than_lines(3, 10, 5, 0..5)]
    #[case::single_line(42, 1, 100, 42..43)]
    #[case::no_lines(42, 0, 100, 43..43)]
    #[case::no_rows(0, 10, 0, 0..0)]
    fn scroll_window_keeps_the_selection_on_screen(
        #[case] selected: usize,
        #[case] capacity: usize,
        #[case] total: usize,
        #[case] expected: Range<usize>,
    ) {
        assert_eq!(scroll_window(selected, capacity, total), expected);
    }

    proptest! {
        #[test]
        fn scroll_window_always_contains_the_selection(
            total in 1usize..5000,
            capacity in 1usize..200,
            selected_seed in any::<usize>(),
        ) {
            let selected = selected_seed % total;
            let window = scroll_window(selected, capacity, total);
            prop_assert!(window.contains(&selected));
            prop_assert!(window.end <= total);
            prop_assert_eq!(window.len(), capacity.min(total));
        }

        #[test]
        fn scroll_window_never_panics(
            selected in any::<usize>(),
            capacity in any::<usize>(),
            total in any::<usize>(),
        ) {
            let window = scroll_window(selected, capacity, total);
            prop_assert!(window.start <= window.end);
        }
    }

    fn state_with_many_processes(count: u32) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.processes = (1..=count)
            .map(|pid| make_process(pid, &format!("proc-{pid:04}"), u64::from(pid)))
            .collect();
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::SelectTab(Tab::Processes));
        state
    }

    fn rendered_lines(state: &AppState, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), state))
            .unwrap();
        let buffer: &Buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|row| {
                (0..buffer.area.width)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect()
            })
            .collect()
    }

    fn highlighted_line(state: &AppState, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), state))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row = (0..buffer.area.height)
            .find(|row| buffer[(1, *row)].bg == Color::DarkGray)
            .expect("one row is highlighted");
        (0..buffer.area.width)
            .map(|column| buffer[(column, row)].symbol())
            .collect()
    }

    #[test]
    fn table_shows_the_selected_process_among_a_thousand() {
        let mut state = state_with_many_processes(1000);
        for _ in 0..500 {
            state.handle_action(Action::NavigateDown);
        }

        let highlighted = highlighted_line(&state, 80, 20);

        assert!(highlighted.contains("proc-0500"), "{highlighted}");
    }

    #[test]
    fn table_keeps_the_last_process_on_the_bottom_line_at_the_end() {
        let mut state = state_with_many_processes(1000);
        for _ in 0..1200 {
            state.handle_action(Action::NavigateDown);
        }

        let lines = rendered_lines(&state, 80, 20);

        // 20 lines: border, header, 16 rows (proc-0016 .. proc-0001), border, footer.
        assert!(lines[2].contains("proc-0016"), "{}", lines[2]);
        assert!(lines[17].contains("proc-0001"), "{}", lines[17]);
        assert!(highlighted_line(&state, 80, 20).contains("proc-0001"));
    }

    #[test]
    fn table_starts_at_the_top_before_the_selection_reaches_the_last_line() {
        let mut state = state_with_many_processes(1000);
        for _ in 0..15 {
            state.handle_action(Action::NavigateDown);
        }

        let lines = rendered_lines(&state, 80, 20);

        assert!(lines[2].contains("proc-1000"), "{}", lines[2]);
        assert!(highlighted_line(&state, 80, 20).contains("proc-0985"));
    }

    #[test]
    fn without_filter_mode_footer_is_1_line_and_filter_slot_is_zero() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, false);
        assert_eq!(layout[0].height, 0); // filter bar hidden
        assert_eq!(layout[1].height, 39); // table fills rest
        assert_eq!(layout[2].height, 1); // footer
        assert_eq!(layout[2].y, 39);
    }

    #[test]
    fn with_filter_mode_filter_is_3_table_shrinks_footer_is_1() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, true);
        assert_eq!(layout[0].height, 3); // filter bar
        assert_eq!(layout[0].y, 0);
        assert_eq!(layout[1].height, 36); // table
        assert_eq!(layout[2].height, 1); // footer
        assert_eq!(layout[2].y, 39);
    }
}
