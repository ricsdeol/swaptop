use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    symbols,
    text::{Line, Span},
    widgets::{Axis, Block, Borders, Chart, Dataset, Gauge, GraphType, Paragraph},
};

use crate::app::{AppState, OverviewPanel, find_overflow};
use crate::platform::{SwapDevice, SwapKind};
use crate::ui::statusbar::Hint;
use crate::ui::{design, health};

pub(super) const CHART_WINDOW_SECS: u32 = 120;

/// Columns the border of the verdict box takes from the text inside.
const VERDICT_BOX_BORDER_COLUMNS: u16 = 2;

/// How much of the overview fits: the pressure and activity boxes need the most rows, then
/// the verdict with their figures collapsed onto one line, and last the verdict alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Density {
    Full,
    Compact,
    Minimal,
}

impl Density {
    const GAUGES_ROWS: u16 = 2;
    const VERDICT_AND_METRICS_ROWS: u16 = 2;
    const SUMMARY_ROWS: u16 = 2;
    const FULL_CHART_MIN_ROWS: u16 = 8;
    const COMPACT_CHART_MIN_ROWS: u16 = 6;
    const FULL_MIN_HEIGHT: u16 = Self::GAUGES_ROWS
        + health::VERDICT_BLOCK_HEIGHT
        + health::BOXES_HEIGHT
        + Self::FULL_CHART_MIN_ROWS
        + Self::SUMMARY_ROWS
        + 4 * design::INNER_GAP;
    const COMPACT_MIN_HEIGHT: u16 = Self::GAUGES_ROWS
        + Self::VERDICT_AND_METRICS_ROWS
        + Self::COMPACT_CHART_MIN_ROWS
        + Self::SUMMARY_ROWS
        + 3 * design::INNER_GAP;

    fn for_height(height: u16) -> Self {
        if height >= Self::FULL_MIN_HEIGHT {
            Self::Full
        } else if height >= Self::COMPACT_MIN_HEIGHT {
            Self::Compact
        } else {
            Self::Minimal
        }
    }

    /// Whether the swap-out line fits. The compact density needs a row beyond its minimum;
    /// the full one takes the row from the chart, so the line shows from the first height of
    /// the full density and is the first thing to go as the terminal shrinks.
    fn has_room_for_swap_out(self, height: u16) -> bool {
        match self {
            Self::Full => true,
            Self::Compact => height > Self::COMPACT_MIN_HEIGHT,
            Self::Minimal => false,
        }
    }
}

/// The collapsed one-line metrics still carry both panels; only the minimal layout drops them.
pub fn shows_metrics(content_height: u16) -> bool {
    Density::for_height(content_height) != Density::Minimal
}

pub fn hints() -> &'static [Hint] {
    &[("j/k", "panel"), ("i", "explain")]
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let density = Density::for_height(area.height);
    let swap_out_width = match density {
        Density::Full => area.width.saturating_sub(VERDICT_BOX_BORDER_COLUMNS),
        Density::Compact | Density::Minimal => area.width,
    };
    let swap_out = density
        .has_room_for_swap_out(area.height)
        .then(|| health::swap_out_line(state, swap_out_width))
        .flatten();
    let swap_out_rows = u16::from(swap_out.is_some());
    match density {
        Density::Full => {
            let layout = split_vertically(
                area,
                &[
                    Constraint::Length(Density::GAUGES_ROWS),
                    Constraint::Length(health::VERDICT_BLOCK_HEIGHT + swap_out_rows),
                    Constraint::Length(health::BOXES_HEIGHT),
                    Constraint::Min(Density::FULL_CHART_MIN_ROWS - swap_out_rows),
                    Constraint::Length(Density::SUMMARY_ROWS),
                ],
            );
            render_gauges(frame, layout[0], state);
            health::render_verdict_block(frame, layout[1], state, swap_out);
            health::render_boxes(frame, layout[2], state);
            render_chart(frame, layout[3], state);
            render_device_summary(frame, layout[4], state);
        }
        Density::Compact => {
            let layout = split_vertically(
                area,
                &[
                    Constraint::Length(Density::GAUGES_ROWS),
                    Constraint::Length(Density::VERDICT_AND_METRICS_ROWS + swap_out_rows),
                    Constraint::Min(Density::COMPACT_CHART_MIN_ROWS),
                    Constraint::Length(Density::SUMMARY_ROWS),
                ],
            );
            render_gauges(frame, layout[0], state);
            let [verdict_row, swap_out_row, metrics_row] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(swap_out_rows),
                Constraint::Length(1),
            ])
            .areas(layout[1]);
            health::render_verdict_line(frame, verdict_row, state);
            if let Some(line) = swap_out {
                frame.render_widget(Paragraph::new(line), swap_out_row);
            }
            health::render_metrics_line(frame, metrics_row, state);
            render_chart(frame, layout[2], state);
            render_device_summary(frame, layout[3], state);
        }
        Density::Minimal => {
            let layout = split_vertically(
                area,
                &[
                    Constraint::Length(2),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ],
            );
            render_gauges(frame, layout[0], state);
            health::render_verdict_line(frame, layout[1], state);
            render_chart(frame, layout[2], state);
        }
    }
}

fn split_vertically(area: Rect, constraints: &[Constraint]) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .spacing(design::INNER_GAP)
        .split(area)
}

fn render_gauges(frame: &mut Frame, area: Rect, state: &AppState) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let Some(snapshot) = &state.current else {
        let placeholder = Paragraph::new(" Waiting for first tick…").style(design::dim());
        frame.render_widget(placeholder, area);
        return;
    };

    let ram_label = format!(
        " RAM   {}  /  {}   ({:.0}%)",
        design::format_bytes(snapshot.ram.used),
        design::format_bytes(snapshot.ram.total),
        snapshot.ram.percent,
    );
    let ram_label = match snapshot.available {
        Some(bytes) => {
            let with_available = format!("{ram_label}   avail {}", design::format_bytes(bytes));
            if with_available.chars().count() <= usize::from(rows[0].width) {
                with_available
            } else {
                ram_label
            }
        }
        None => ram_label,
    };
    render_usage_gauge(frame, rows[0], snapshot.ram.percent, &ram_label);
    mark_focused_gauge(frame, rows[0], state.overview_panel == OverviewPanel::Ram);

    let swap_label = if snapshot.swap.total == 0 {
        " Swap  no swap configured".to_string()
    } else {
        format!(
            " Swap {}{}  /  {}   ({:.0}%)",
            zram_full_hint(&state.devices),
            design::format_bytes(snapshot.swap.used),
            design::format_bytes(snapshot.swap.total),
            snapshot.swap.percent,
        )
    };
    render_usage_gauge(frame, rows[1], snapshot.swap.percent, &swap_label);
    mark_focused_gauge(frame, rows[1], state.overview_panel == OverviewPanel::Swap);
}

/// Takes the first cell of the bar, keeping its colours, so the label does not move.
fn mark_focused_gauge(frame: &mut Frame, area: Rect, focused: bool) {
    let area = area.intersection(frame.area());
    if focused && !area.is_empty() {
        frame.buffer_mut()[(area.left(), area.top())].set_symbol(design::FOCUS_MARKER);
    }
}

/// Sits before the figures, so a narrow gauge cuts the percentage first and keeps the warning.
fn zram_full_hint(devices: &[SwapDevice]) -> &'static str {
    match find_overflow(devices) {
        Some(overflow) if overflow.full.iter().any(|full| full.kind == SwapKind::Zram) => {
            " zram full  "
        }
        _ => " ",
    }
}

/// The label is drawn by hand because ratatui forces one text colour across the whole
/// label, which is unreadable on either the light fill or the dark track.
fn render_usage_gauge(frame: &mut Frame, area: Rect, percent: f32, label: &str) {
    let area = area.intersection(frame.area());
    if area.is_empty() {
        return;
    }
    let ratio = (f64::from(percent) / 100.0).clamp(0.0, 1.0);
    let fill_color = design::usage_color(percent);
    frame.render_widget(
        Gauge::default()
            .gauge_style(design::gauge_fill(fill_color))
            .ratio(ratio)
            .label(""),
        area,
    );

    let fill_end = area.left() + filled_columns(area.width, ratio);
    let label_width = u16::try_from(label.chars().count())
        .unwrap_or(u16::MAX)
        .min(area.width);
    let label_start = area.left() + (area.width - label_width) / 2;
    let row = area.top() + area.height / 2;
    let buffer = frame.buffer_mut();
    for (column, character) in (label_start..label_start + label_width).zip(label.chars()) {
        buffer[(column, row)]
            .set_char(character)
            .set_style(design::gauge_label(fill_color, column < fill_end));
    }
}

/// Same rounding ratatui's `Gauge` uses for its fill, so the label colour switches exactly
/// where the bar does.
fn filled_columns(width: u16, ratio: f64) -> u16 {
    let filled = (f64::from(width) * ratio).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "ratio is clamped to 0..=1, so the product fits in u16"
    )]
    let filled = filled as u16;
    filled.min(width)
}

fn render_chart(frame: &mut Frame, area: Rect, state: &AppState) {
    let now_secs = state.start_time.elapsed().as_secs_f64();

    let window = f64::from(CHART_WINDOW_SECS);
    let x_max = now_secs.max(window);
    let x_min = (x_max - window).max(0.0);

    let plot_rows = area.height.saturating_sub(CHART_CHROME_ROWS);
    let overlaps = overlap_runs(
        state.ram_history.points(),
        state.swap_history.points(),
        plot_rows,
    );
    let mut datasets = vec![
        Dataset::default()
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(design::ram_series())
            .data(state.ram_history.points()),
        Dataset::default()
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(design::swap_series())
            .data(state.swap_history.points()),
    ];
    datasets.extend(overlaps.iter().map(|run| {
        Dataset::default()
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(design::overlap_series())
            .data(run)
    }));

    let window_label = if now_secs < window {
        format!("-{:.0}s", now_secs.floor())
    } else {
        format!("-{:.0}s", window)
    };

    let block = chart_block();
    let inner = block.inner(area);
    let chart = Chart::new(datasets)
        .block(block)
        .x_axis(
            Axis::default()
                .style(design::dim())
                .bounds([x_min, x_max])
                .labels(vec![
                    Span::styled(window_label, design::dim()),
                    Span::styled("now", design::dim()),
                ]),
        )
        .y_axis(
            Axis::default()
                .style(design::dim())
                .bounds([0.0, 100.0])
                .labels(vec![
                    Span::styled("  0%", design::dim()),
                    Span::styled(" 50%", design::dim()),
                    Span::styled("100%", design::dim()),
                ]),
        );

    frame.render_widget(chart, area);
    if now_secs < window {
        render_collecting_note(frame, inner, now_secs);
    }
}

/// The note sits mid-height on the right and gives way once the history reaches it.
fn render_collecting_note(frame: &mut Frame, inner: Rect, now_secs: f64) {
    let note = format!(
        "collecting… ({}s of {CHART_WINDOW_SECS}s) ",
        now_secs.floor()
    );
    let note_width = u16::try_from(note.chars().count()).unwrap_or(u16::MAX);
    let note_column = inner.width.saturating_sub(note_width);
    let history_end = f64::from(inner.width) * now_secs / f64::from(CHART_WINDOW_SECS);
    if inner.height < 3 || history_end >= f64::from(note_column) {
        return;
    }
    let note_area = Rect::new(
        inner.right() - note_width,
        inner.top() + inner.height / 2,
        note_width,
        1,
    );
    frame.render_widget(Paragraph::new(note).style(design::dim()), note_area);
}

fn chart_block() -> Block<'static> {
    Block::default()
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled("Memory History", design::strong()),
            Span::raw("  "),
            Span::styled("━━", design::ram_series()),
            Span::styled(" RAM  ", design::ram_series()),
            Span::styled("━━", design::swap_series()),
            Span::styled(" Swap  ", design::swap_series()),
            Span::styled("━━", design::overlap_series()),
            Span::styled(" RAM = Swap ", design::overlap_series()),
        ]))
        .borders(Borders::ALL)
        .border_style(design::dim())
}

/// Rows taken by the chart's borders and its x axis line and labels.
const CHART_CHROME_ROWS: u16 = 4;

/// A terminal cell holds one colour, so wherever both lines fall in the same cell row the
/// line drawn last hides the other. Those stretches are returned so they can be drawn in
/// their own colour on top.
fn overlap_runs(
    ram_points: &[(f64, f64)],
    swap_points: &[(f64, f64)],
    plot_rows: u16,
) -> Vec<Vec<(f64, f64)>> {
    let last_row = f64::from(plot_rows.saturating_sub(1));
    let cell_row = |percent: f64| {
        (percent / 100.0 * f64::from(plot_rows))
            .floor()
            .min(last_row)
    };

    let mut runs = Vec::new();
    let mut current_run = Vec::new();
    for (ram_point, swap_point) in ram_points.iter().zip(swap_points) {
        let shares_a_cell =
            ram_point.0 == swap_point.0 && cell_row(ram_point.1) == cell_row(swap_point.1);
        if shares_a_cell {
            current_run.push(*ram_point);
        } else if !current_run.is_empty() {
            runs.push(std::mem::take(&mut current_run));
        }
    }
    if !current_run.is_empty() {
        runs.push(current_run);
    }
    runs
}

fn render_device_summary(frame: &mut Frame, area: Rect, state: &AppState) {
    let count = state.devices.len();
    let total_bytes: u64 = state.devices.iter().map(|device| device.total).sum();

    let uptime = state.start_time.elapsed().as_secs();
    let (hours, minutes, seconds) = (uptime / 3600, (uptime % 3600) / 60, uptime % 60);

    let line = Line::from(vec![
        Span::raw("  "),
        Span::styled("Devices active: ", design::dim()),
        Span::styled(count.to_string(), design::strong()),
        Span::styled("   Total swap: ", design::dim()),
        Span::styled(design::format_bytes(total_bytes), design::strong()),
        Span::styled("   Uptime: ", design::dim()),
        Span::styled(
            format!("{hours:02}:{minutes:02}:{seconds:02}"),
            design::highlight(),
        ),
    ]);

    frame.render_widget(Paragraph::new(line), area);
}

#[cfg(test)]
mod tests {
    use super::overlap_runs;
    use crate::actions::Action;
    use crate::app::AppState;
    use crate::app::test_helpers::{make_caps, make_snapshot};
    use crate::platform::SwapInfo;
    use ratatui::style::Color;
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Duration;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn chart_cells_in(state: &AppState, color: Color) -> usize {
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, state))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .filter(|cell| cell.fg == color)
            .filter(|cell| {
                cell.symbol()
                    .chars()
                    .any(|symbol| ('\u{2801}'..='\u{28FF}').contains(&symbol))
            })
            .count()
    }

    #[test]
    fn chart_draws_both_the_ram_and_the_swap_lines() {
        let mut state = AppState::new(make_caps(), false);
        for second in 0..5 {
            let mut snapshot = make_snapshot();
            snapshot.timestamp = state.start_time + Duration::from_secs(second);
            snapshot.ram = SwapInfo::new(16 * GIB, 8 * GIB);
            snapshot.swap = SwapInfo::new(4 * GIB, GIB);
            state.handle_action(Action::UpdateSnapshot(snapshot));
        }

        assert!(chart_cells_in(&state, Color::Cyan) > 0, "RAM line missing");
        assert!(
            chart_cells_in(&state, Color::Yellow) > 0,
            "swap line missing"
        );
        assert_eq!(
            chart_cells_in(&state, Color::White),
            0,
            "no overlap expected"
        );
    }

    #[rstest::rstest]
    #[case::green_fill_ends_inside_the_label(8 * GIB, true)]
    #[case::yellow_fill_ends_inside_the_label(10 * GIB, true)]
    #[case::red_fill_covers_the_whole_label(15 * GIB, false)]
    fn gauge_label_is_dark_on_the_fill_and_light_on_the_track(
        #[case] ram_used: u64,
        #[case] label_crosses_the_fill_end: bool,
    ) {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.ram = SwapInfo::new(16 * GIB, ram_used);
        state.handle_action(Action::UpdateSnapshot(snapshot));

        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &state))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let gauge_row = (0..buffer.area.height)
            .find(|&row| {
                (0..buffer.area.width)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
                    .contains("RAM ")
            })
            .expect("RAM gauge row");
        let fill_color =
            crate::ui::design::usage_color(state.current.as_ref().unwrap().ram.percent);

        let label_cells: Vec<_> = (0..buffer.area.width)
            .map(|column| &buffer[(column, gauge_row)])
            .filter(|cell| {
                cell.symbol()
                    .chars()
                    .all(|symbol| symbol.is_ascii_graphic())
            })
            .collect();
        let on_fill = label_cells
            .iter()
            .filter(|cell| cell.bg == fill_color)
            .count();
        assert!(on_fill > 0, "the fill must show under the label");
        assert_eq!(on_fill < label_cells.len(), label_crosses_the_fill_end);
        for cell in label_cells {
            let expected_text = if cell.bg == fill_color {
                Color::Black
            } else {
                Color::White
            };
            assert_eq!(
                cell.fg,
                expected_text,
                "cell {:?} on {:?}",
                cell.symbol(),
                cell.bg
            );
        }
    }

    #[rstest::rstest]
    #[case::no_overlap(&[(0.0, 20.0)], &[(0.0, 80.0)], vec![])]
    #[case::same_row_splits_into_runs(
        &[(0.0, 47.0), (1.0, 47.0), (2.0, 20.0), (3.0, 47.0)],
        &[(0.0, 48.0), (1.0, 49.0), (2.0, 80.0), (3.0, 45.0)],
        vec![vec![(0.0, 47.0), (1.0, 47.0)], vec![(3.0, 47.0)]],
    )]
    #[case::neighbouring_rows_do_not_overlap(&[(0.0, 39.0)], &[(0.0, 41.0)], vec![])]
    #[case::full_usage_shares_the_top_row(&[(0.0, 100.0)], &[(0.0, 95.0)], vec![vec![(0.0, 100.0)]])]
    #[case::different_times_never_overlap(&[(0.0, 47.0)], &[(1.0, 47.0)], vec![])]
    fn overlap_runs_keep_the_stretches_that_share_a_cell_row(
        #[case] ram_points: &[(f64, f64)],
        #[case] swap_points: &[(f64, f64)],
        #[case] expected: Vec<Vec<(f64, f64)>>,
    ) {
        assert_eq!(overlap_runs(ram_points, swap_points, 10), expected);
    }

    #[test]
    fn coinciding_ram_and_swap_are_drawn_in_the_overlap_color() {
        let mut state = AppState::new(make_caps(), false);
        for second in 0..5 {
            let mut snapshot = make_snapshot();
            snapshot.timestamp = state.start_time + Duration::from_secs(second);
            snapshot.ram = SwapInfo::new(303 * GIB / 10, 143 * GIB / 10);
            snapshot.swap = SwapInfo::new(38 * GIB, 183 * GIB / 10);
            state.handle_action(Action::UpdateSnapshot(snapshot));
        }

        assert!(
            chart_cells_in(&state, Color::White) > 0,
            "overlap not shown"
        );
    }
}
