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

    // RAM
    let ram_ratio = (snapshot.ram.percent as f64 / 100.0).clamp(0.0, 1.0);
    let ram_color = design::usage_color(snapshot.ram.percent);
    let ram_label = format!(
        " RAM   {}  /  {}   ({:.0}%)",
        human_bytes(snapshot.ram.used as f64),
        human_bytes(snapshot.ram.total as f64),
        snapshot.ram.percent,
    );
    frame.render_widget(
        Gauge::default()
            .gauge_style(
                Style::default()
                    .fg(ram_color)
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .ratio(ram_ratio)
            .label(Span::styled(ram_label, design::strong())),
        rows[0],
    );

    // Swap
    let swap_ratio = (snapshot.swap.percent as f64 / 100.0).clamp(0.0, 1.0);
    let swap_color = design::usage_color(snapshot.swap.percent);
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
    frame.render_widget(
        Gauge::default()
            .gauge_style(
                Style::default()
                    .fg(swap_color)
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .ratio(swap_ratio)
            .label(Span::styled(swap_label, design::strong())),
        rows[1],
    );
}

// ── Combined history chart ────────────────────────────────────────────────────

fn render_chart(frame: &mut Frame, area: Rect, state: &AppState) {
    let now_secs = state.start_time.elapsed().as_secs_f64();

    // Show a rolling 120-second window
    let window = 120.0_f64;
    let x_max = now_secs.max(window);
    let x_min = (x_max - window).max(0.0);

    let datasets = vec![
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
                    Span::styled(" Swap ", Style::default().fg(Color::Yellow)),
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
    use super::build_overview_layout;
    use crate::ui::design::INNER_GAP;
    use ratatui::layout::Rect;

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
