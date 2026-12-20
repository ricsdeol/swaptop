use std::ops::Range;

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState},
};

use crate::actions::{SortColumn, SortDirection};
use crate::app::{AppState, GroupBy, Overlay, TableRow};
use crate::platform::ProcessRow;
use crate::ui::design;
use crate::ui::statusbar::Hint;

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
}

fn build_layout(area: Rect, filter_mode: bool) -> std::rc::Rc<[Rect]> {
    let filter_height = if filter_mode { 3 } else { 0 };
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(filter_height), // [0] filter bar
            Constraint::Min(0),                // [1] table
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
                .border_style(design::warning()),
        )
        .style(design::body());
    frame.render_widget(paragraph, area);
}

pub fn hints(state: &AppState) -> &'static [Hint] {
    if matches!(state.overlay, Overlay::Filter) {
        &[("Enter/Esc", "exit filter"), ("Backspace", "delete char")]
    } else if !state.is_grouped() {
        &[
            ("j/k", "navigate"),
            ("s", "sort"),
            ("g", "group"),
            ("/", "filter"),
            ("Enter", "details"),
        ]
    } else {
        &[
            ("j/k", "navigate"),
            ("Enter", "expand/details"),
            ("s", "sort"),
            ("g", "group"),
            ("/", "filter"),
        ]
    }
}

fn render_platform_banner(frame: &mut Frame, area: Rect) {
    let paragraph = Paragraph::new(Span::styled(
        "  Swap usage per process is not available on this platform",
        design::warning(),
    ));
    frame.render_widget(paragraph, area);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Pid,
    Name,
    User,
    Procs,
    Rss,
    Swap,
    SwapRate,
    Cpu,
}

impl Column {
    fn header(self) -> &'static str {
        match self {
            Self::Pid => "PID",
            Self::Name => "Name",
            Self::User => "User",
            Self::Procs => "Procs",
            Self::Rss => "RSS",
            Self::Swap => "Swap",
            Self::SwapRate => "Swap Δ",
            Self::Cpu => "CPU%",
        }
    }

    /// Width of every column but `Name`, which takes what the others leave.
    fn width(self) -> u16 {
        match self {
            Self::Pid => 7,
            Self::Name => MIN_NAME_WIDTH,
            Self::User => 10,
            Self::Procs => 5,
            Self::Rss | Self::Swap => 10,
            Self::SwapRate => 12,
            Self::Cpu => 7,
        }
    }

    fn sort_column(self) -> Option<SortColumn> {
        match self {
            Self::Pid => Some(SortColumn::Pid),
            Self::Name => Some(SortColumn::Name),
            Self::User => Some(SortColumn::User),
            Self::Procs => None,
            Self::Rss => Some(SortColumn::Rss),
            Self::Swap => Some(SortColumn::Swap),
            Self::SwapRate => Some(SortColumn::SwapRate),
            Self::Cpu => Some(SortColumn::Cpu),
        }
    }

    fn is_numeric(self) -> bool {
        !matches!(self, Self::Name | Self::User)
    }
}

const MIN_NAME_WIDTH: u16 = 14;
const COLUMN_SPACING: u16 = 1;
const DROP_ORDER: [Column; 5] = [
    Column::User,
    Column::Pid,
    Column::Cpu,
    Column::Rss,
    Column::Procs,
];

fn columns_for(group_by: GroupBy, width: u16) -> Vec<Column> {
    let mut columns = if group_by == GroupBy::None {
        vec![
            Column::Pid,
            Column::Name,
            Column::User,
            Column::Rss,
            Column::Swap,
            Column::SwapRate,
            Column::Cpu,
        ]
    } else {
        vec![
            Column::Name,
            Column::Procs,
            Column::Rss,
            Column::Swap,
            Column::SwapRate,
            Column::Cpu,
        ]
    };
    let needed = |columns: &[Column]| {
        let gaps = u16::try_from(columns.len().saturating_sub(1)).unwrap_or(0) * COLUMN_SPACING;
        columns.iter().map(|column| column.width()).sum::<u16>() + gaps
    };
    for dropped in DROP_ORDER {
        if needed(&columns) <= width {
            break;
        }
        columns.retain(|column| *column != dropped);
    }
    columns
}

/// What `Name` is left with once the other columns and the gaps are paid for.
fn name_width(columns: &[Column], width: u16) -> usize {
    let others: u16 = columns
        .iter()
        .filter(|column| **column != Column::Name)
        .map(|column| column.width() + COLUMN_SPACING)
        .sum();
    usize::from(width.saturating_sub(others))
}

fn footer_height(inner_height: u16) -> u16 {
    match inner_height {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    }
}

fn render_table(frame: &mut Frame, area: Rect, state: &AppState) {
    let block = table_block(state);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let footer_rows = footer_height(inner.height);
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(footer_rows)])
        .split(inner);
    render_footer(frame, parts[1], state);

    let visible_count = state.filtered_len();
    if visible_count == 0 {
        let paragraph = Paragraph::new("  No processes found").style(design::dim());
        frame.render_widget(paragraph, parts[0]);
        return;
    }

    let columns = columns_for(state.group_by(), inner.width);
    let name_cell_width = name_width(&columns, inner.width);
    let selected = state.selected_row.min(visible_count - 1);
    let window = scroll_window(selected, table_row_capacity(parts[0]), visible_count);

    let rows: Vec<Row> = state
        .visible_rows()
        .enumerate()
        .skip(window.start)
        .take(window.len())
        .map(|(row_index, row)| {
            let cells = columns
                .iter()
                .map(|column| cell_for(*column, row, row_index == selected, name_cell_width, state))
                .collect::<Vec<_>>();
            Row::new(cells)
        })
        .collect();

    let widths: Vec<Constraint> = columns
        .iter()
        .map(|column| match column {
            Column::Name => Constraint::Fill(1),
            other => Constraint::Length(other.width()),
        })
        .collect();
    let header = Row::new(
        columns
            .iter()
            .map(|column| header_cell(*column, state))
            .collect::<Vec<_>>(),
    )
    .style(design::accent())
    .height(1);

    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(COLUMN_SPACING)
        .row_highlight_style(design::selected_row());

    let mut table_state = TableState::default();
    if window.contains(&selected) {
        table_state.select(Some(selected - window.start));
    }
    frame.render_stateful_widget(table, parts[0], &mut table_state);
}

fn table_block(state: &AppState) -> Block<'static> {
    let title = if !state.is_grouped() {
        " Processes ".to_string()
    } else {
        format!(" Processes · group: {} ", state.group_by().label())
    };
    let mut block = Block::default()
        .title(Span::styled(title, design::accent()))
        .borders(Borders::ALL)
        .border_style(design::dim());
    if !state.filter_text().is_empty() {
        block = block.title(
            Line::from(Span::styled(
                format!(" filter: {} ", state.filter_text()),
                design::warning(),
            ))
            .right_aligned(),
        );
    }
    block
}

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState) {
    if area.height == 0 {
        return;
    }
    let summary = state.summary();
    let mut text = format!("{} processes", summary.process_count);
    if state.is_grouped() {
        text.push_str(&format!(" in {} groups", summary.group_count));
    }
    text.push_str(&format!(
        " · total swap {}",
        design::format_bytes(summary.total_swap)
    ));
    if !summary.swapping_out.is_empty() {
        text.push_str(&format!(
            " · swapping out: {}",
            summary.swapping_out.join(", ")
        ));
    }
    let mut lines = Vec::new();
    if area.height >= 2 {
        lines.push(Line::from(Span::styled(
            "─".repeat(usize::from(area.width)),
            design::dim(),
        )));
    }
    lines.push(Line::from(Span::styled(text, design::body())));
    frame.render_widget(Paragraph::new(lines), area);
}

fn cell_for<'a>(
    column: Column,
    row: TableRow<'a>,
    is_selected: bool,
    name_width: usize,
    state: &AppState,
) -> Cell<'a> {
    let has_per_process = state.capabilities.has_per_process;
    let no_swap_data = || Cell::from(right_aligned("—".to_string(), design::dim()));
    match (column, row) {
        (Column::Name, TableRow::Group(group)) => {
            let marker = if group.expanded { "▼" } else { "▶" };
            Cell::from(Line::from(Span::styled(
                format!("{marker} {}", group.label),
                design::strong(),
            )))
        }
        (Column::Name, TableRow::Process(process)) => Cell::from(process_name_line(
            process,
            name_width,
            is_selected,
            state.is_grouped(),
        )),
        (Column::Pid, TableRow::Process(process)) => {
            Cell::from(right_aligned(process.pid.to_string(), design::body()))
        }
        (Column::User, TableRow::Process(process)) => Cell::from(process.user.clone()),
        (Column::Procs, TableRow::Group(group)) => Cell::from(right_aligned(
            group.process_count.to_string(),
            design::body(),
        )),
        (Column::Rss, TableRow::Group(group)) => Cell::from(right_aligned(
            design::format_bytes(group.rss),
            design::body(),
        )),
        (Column::Rss, TableRow::Process(process)) => Cell::from(right_aligned(
            design::format_bytes(process.rss),
            design::body(),
        )),
        (Column::Swap, _) if !has_per_process => no_swap_data(),
        (Column::SwapRate, _) if !has_per_process => no_swap_data(),
        (Column::Swap, TableRow::Group(group)) => Cell::from(right_aligned(
            design::format_bytes(group.swap),
            design::body(),
        )),
        (Column::Swap, TableRow::Process(process)) => Cell::from(right_aligned(
            design::format_bytes(process.swap),
            design::body(),
        )),
        (Column::SwapRate, TableRow::Group(group)) => Cell::from(right_aligned(
            design::format_rate(group.swap_rate),
            design::rate(group.swap_rate),
        )),
        (Column::SwapRate, TableRow::Process(process)) => {
            let rate = state.process_swap_rate(process.pid);
            Cell::from(right_aligned(design::format_rate(rate), design::rate(rate)))
        }
        (Column::Cpu, TableRow::Group(group)) => Cell::from(right_aligned(
            format!("{:.1}%", group.cpu_percent),
            design::body(),
        )),
        (Column::Cpu, TableRow::Process(process)) => Cell::from(right_aligned(
            format!("{:.1}%", process.cpu_percent),
            design::body(),
        )),
        (Column::Pid | Column::User | Column::Procs, _) => Cell::from(""),
    }
}

fn right_aligned(text: String, style: ratatui::style::Style) -> Line<'static> {
    Line::from(Span::styled(text, style)).right_aligned()
}

/// The command name in a strong style and, while it fits, the executable path dimmed and cut
/// in the middle so the binary stays readable. Inside a group the pid leads the line, since
/// the PID column is not shown there.
fn process_name_line(
    process: &ProcessRow,
    width: usize,
    row_selected: bool,
    inside_group: bool,
) -> Line<'static> {
    let mut spans = Vec::new();
    let mut used = 0;
    if inside_group {
        let prefix = if width >= ROOMY_NAME_WIDTH {
            format!("    {:>7}  ", process.pid)
        } else {
            format!("  {} ", process.pid)
        };
        used += prefix.chars().count();
        spans.push(Span::styled(prefix, design::dim()));
    }
    used += process.name.chars().count();
    spans.push(Span::styled(process.name.clone(), design::strong()));
    if let Some(path) = &process.exe_path {
        let room = width.saturating_sub(used + 1);
        if room >= MIN_PATH_WIDTH {
            let shown = truncate_middle(&home_relative(path, &process.user), room);
            spans.push(Span::raw(" "));
            spans.push(Span::styled(shown, design::exe_path(row_selected)));
        }
    }
    Line::from(spans)
}

const MIN_PATH_WIDTH: usize = 6;
/// Below this the pid of a group member loses its alignment padding, so a narrow table
/// keeps room for the command name.
const ROOMY_NAME_WIDTH: usize = 30;

/// `/home/<user>/x` as `~/x`, so the part that tells binaries apart gets the room.
fn home_relative(path: &str, user: &str) -> String {
    match path.strip_prefix(&format!("/home/{user}/")) {
        Some(rest) if !user.is_empty() => format!("~/{rest}"),
        _ => path.to_string(),
    }
}

/// Cuts `text` to `width` characters with an ellipsis in the middle, keeping more of the
/// tail, where the binary name is.
fn truncate_middle(text: &str, width: usize) -> String {
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= width {
        return text.to_string();
    }
    match width {
        0 => String::new(),
        1 => "…".to_string(),
        _ => {
            let kept = width - 1;
            let tail = (kept * 2).div_ceil(3);
            let head = kept - tail;
            let head_text: String = characters[..head].iter().collect();
            let tail_text: String = characters[characters.len() - tail..].iter().collect();
            format!("{head_text}…{tail_text}")
        }
    }
}

/// Rows left for processes once the header is drawn.
fn table_row_capacity(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(1))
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

fn header_cell(column: Column, state: &AppState) -> Cell<'static> {
    let indicator = match column.sort_column() {
        Some(sort_column) if sort_column == state.sort_column => {
            if state.sort_direction == SortDirection::Desc {
                " ▾"
            } else {
                " ▲"
            }
        }
        _ => "",
    };
    let label = format!("{}{indicator}", column.header());
    if column.is_numeric() {
        Cell::from(Line::from(label).right_aligned())
    } else {
        Cell::from(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::Tab;
    use crate::app::test_helpers::{make_caps, make_process, make_snapshot};
    use proptest::prelude::*;
    use ratatui::layout::Rect;
    use ratatui::style::Color;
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

        // 20 lines: border, header, 15 rows (proc-0015 .. proc-0001), rule, summary, border.
        assert!(lines[2].contains("proc-0015"), "{}", lines[2]);
        assert!(lines[16].contains("proc-0001"), "{}", lines[16]);
        assert!(lines[18].contains("1000 processes"), "{}", lines[18]);
        assert!(highlighted_line(&state, 80, 20).contains("proc-0001"));
    }

    #[test]
    fn table_starts_at_the_top_before_the_selection_reaches_the_last_line() {
        let mut state = state_with_many_processes(1000);
        for _ in 0..14 {
            state.handle_action(Action::NavigateDown);
        }

        let lines = rendered_lines(&state, 80, 20);

        assert!(lines[2].contains("proc-1000"), "{}", lines[2]);
        assert!(highlighted_line(&state, 80, 20).contains("proc-0986"));
    }

    #[test]
    fn an_expanded_member_keeps_its_command_readable_at_40_columns() {
        let mut state = state_with_many_processes(3);
        state.handle_action(Action::CycleProcessGrouping);
        state.handle_action(Action::ExpandSelectedGroup);

        let lines = rendered_lines(&state, 40, 14);

        assert!(
            lines.iter().any(|line| line.contains("  3 proc-0")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_filter_without_matches_keeps_the_summary() {
        let mut state = state_with_many_processes(3);
        for character in "zzz".chars() {
            state.handle_action(Action::FilterChar(character));
        }

        let lines = rendered_lines(&state, 80, 14);

        assert!(lines.iter().any(|line| line.contains("No processes found")));
        assert!(lines.iter().any(|line| line.contains("0 processes")));
    }

    #[test]
    fn without_filter_mode_the_table_fills_the_area() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, false);
        assert_eq!(layout[0].height, 0); // filter bar hidden
        assert_eq!(layout[1].height, 40); // table fills rest
    }

    #[test]
    fn with_filter_mode_the_filter_bar_is_3_and_the_table_shrinks() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, true);
        assert_eq!(layout[0].height, 3); // filter bar
        assert_eq!(layout[0].y, 0);
        assert_eq!(layout[1].height, 37); // table
    }

    #[rstest]
    #[case::fits("/usr/bin/steam", 20, "/usr/bin/steam")]
    #[case::exact("/usr/bin/steam", 14, "/usr/bin/steam")]
    #[case::keeps_the_binary(
        "~/.local/share/Steam/ubuntu12_32/steamrt64/steam",
        26,
        "~/.local…2/steamrt64/steam"
    )]
    #[case::one_column("/usr/bin/steam", 1, "…")]
    #[case::nothing("/usr/bin/steam", 0, "")]
    fn truncate_middle_keeps_the_tail_of_a_path(
        #[case] text: &str,
        #[case] width: usize,
        #[case] expected: &str,
    ) {
        let cut = truncate_middle(text, width);
        assert_eq!(cut, expected);
        assert!(cut.chars().count() <= width);
    }

    #[rstest]
    #[case::inside_home("/home/ana/.local/bin/steam", "ana", "~/.local/bin/steam")]
    #[case::another_user("/home/bob/bin/steam", "ana", "/home/bob/bin/steam")]
    #[case::system_path("/usr/bin/steam", "ana", "/usr/bin/steam")]
    #[case::blank_user("/home//bin/x", "", "/home//bin/x")]
    fn home_relative_shortens_only_the_owners_home(
        #[case] path: &str,
        #[case] user: &str,
        #[case] expected: &str,
    ) {
        assert_eq!(home_relative(path, user), expected);
    }

    #[rstest]
    #[case::wide_ungrouped(GroupBy::None, 120, 7)]
    #[case::narrow_enough_for_all(GroupBy::None, 76, 7)]
    #[case::drops_user_first(GroupBy::None, 75, 6)]
    #[case::forty_ungrouped(GroupBy::None, 38, 3)]
    #[case::wide_grouped(GroupBy::App, 120, 6)]
    #[case::forty_grouped(GroupBy::App, 38, 3)]
    fn narrow_tables_give_up_columns_but_never_name(
        #[case] group_by: GroupBy,
        #[case] width: u16,
        #[case] expected_columns: usize,
    ) {
        let columns = columns_for(group_by, width);
        assert_eq!(columns.len(), expected_columns);
        assert!(columns.contains(&Column::Name));
        assert!(columns.contains(&Column::Swap));
        assert!(columns.contains(&Column::SwapRate));
    }

    #[rstest]
    #[case::tiny(2, 0)]
    #[case::small(5, 1)]
    #[case::regular(30, 2)]
    fn the_footer_gives_way_before_the_rows_do(#[case] inner_height: u16, #[case] expected: u16) {
        assert_eq!(footer_height(inner_height), expected);
    }
}
