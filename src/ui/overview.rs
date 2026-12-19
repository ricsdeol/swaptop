use human_bytes::human_bytes;
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols,
    text::{Line, Span},
    widgets::{Axis, Block, Borders, Chart, Dataset, Gauge, GraphType, Paragraph},
};

use crate::app::AppState;
use crate::ui::design;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let layout = build_overview_layout(area);
    render_gauges(frame, layout[0], state);
    render_chart(frame, layout[1], state);
    render_device_summary(frame, layout[2], state);
}

fn build_overview_layout(area: Rect) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // [0] gauges
            Constraint::Min(8),    // [1] history chart
            Constraint::Length(2), // [2] device summary
        ])
        .spacing(design::INNER_GAP)
        .split(area)
}

// ── Gauges ────────────────────────────────────────────────────────────────────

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
        human_bytes(snapshot.ram.used as f64),
        human_bytes(snapshot.ram.total as f64),
        snapshot.ram.percent,
    );
    render_usage_gauge(frame, rows[0], snapshot.ram.percent, &ram_label);

    let swap_label = if snapshot.swap.total == 0 {
        " Swap  no swap configured".to_string()
    } else {
        format!(
            " Swap  {}  /  {}   ({:.0}%)",
            human_bytes(snapshot.swap.used as f64),
            human_bytes(snapshot.swap.total as f64),
            snapshot.swap.percent,
        )
    };
    render_usage_gauge(frame, rows[1], snapshot.swap.percent, &swap_label);
}

const GAUGE_TRACK: Color = Color::DarkGray;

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
            .gauge_style(Style::default().fg(fill_color).bg(GAUGE_TRACK))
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
        let (text, background) = if column < fill_end {
            (Color::Black, fill_color)
        } else {
            (Color::White, GAUGE_TRACK)
        };
        buffer[(column, row)].set_char(character).set_style(
            Style::default()
                .fg(text)
                .bg(background)
                .add_modifier(Modifier::BOLD),
        );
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

// ── Combined history chart ────────────────────────────────────────────────────

fn render_chart(frame: &mut Frame, area: Rect, state: &AppState) {
    let now_secs = state.start_time.elapsed().as_secs_f64();

    // Show a rolling 120-second window
    let window = 120.0_f64;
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
            .name("RAM")
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(Color::Cyan))
            .data(state.ram_history.points()),
        Dataset::default()
            .name("Swap")
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(Color::Yellow))
            .data(state.swap_history.points()),
    ];
    datasets.extend(overlaps.iter().map(|run| {
        Dataset::default()
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(OVERLAP_COLOR))
            .data(run)
    }));

    let window_label = if now_secs < window {
        format!("-{:.0}s", now_secs.floor())
    } else {
        format!("-{:.0}s", window)
    };

    let chart = Chart::new(datasets)
        .block(
            Block::default()
                .title(Line::from(vec![
                    Span::raw(" "),
                    Span::styled("Memory History", design::strong()),
                    Span::raw("  "),
                    Span::styled("━━", Style::default().fg(Color::Cyan)),
                    Span::styled(" RAM  ", Style::default().fg(Color::Cyan)),
                    Span::styled("━━", Style::default().fg(Color::Yellow)),
                    Span::styled(" Swap  ", Style::default().fg(Color::Yellow)),
                    Span::styled("━━", Style::default().fg(OVERLAP_COLOR)),
                    Span::styled(" RAM = Swap ", Style::default().fg(OVERLAP_COLOR)),
                ]))
                .borders(Borders::ALL)
                .border_style(design::dim()),
        )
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
}

/// Rows taken by the chart's borders and its x axis line and labels.
const CHART_CHROME_ROWS: u16 = 4;
const OVERLAP_COLOR: Color = Color::White;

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

// ── Device summary line ───────────────────────────────────────────────────────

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
        Span::styled(human_bytes(total_bytes as f64), design::strong()),
        Span::styled("   Uptime: ", design::dim()),
        Span::styled(
            format!("{hours:02}:{minutes:02}:{seconds:02}"),
            Style::default().fg(Color::Cyan),
        ),
    ]);

    frame.render_widget(Paragraph::new(line), area);
}

#[cfg(test)]
mod tests {
    use super::{build_overview_layout, overlap_runs};
    use crate::actions::Action;
    use crate::app::AppState;
    use crate::app::test_helpers::{make_caps, make_snapshot};
    use crate::platform::SwapInfo;
    use crate::ui::design::INNER_GAP;
    use ratatui::layout::Rect;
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

    #[test]
    fn gauges_start_at_top() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_overview_layout(area);
        assert_eq!(layout[0].y, 0);
        assert_eq!(layout[0].height, 2);
    }

    #[test]
    fn chart_starts_after_gauges_plus_inner_gap() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_overview_layout(area);
        assert_eq!(layout[1].y, 2 + INNER_GAP);
    }

    #[test]
    fn device_summary_occupies_last_two_rows() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_overview_layout(area);
        assert_eq!(layout[2].y, area.height - 2);
        assert_eq!(layout[2].height, 2);
    }

    #[test]
    fn layout_stable_on_minimal_terminal() {
        // minimum: 2 (gauges) + INNER_GAP(1) + 8 (chart Min) + INNER_GAP(1) + 2 (device) = 14
        let area = Rect::new(0, 0, 40, 14);
        let layout = build_overview_layout(area);
        assert_eq!(layout[1].height, 8);
    }
}
