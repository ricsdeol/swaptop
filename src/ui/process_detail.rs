use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
    symbols,
    text::{Line, Span, Text},
    widgets::{Axis, Block, Borders, Chart, Clear, Dataset, GraphType, Paragraph},
};

use std::collections::VecDeque;
use std::time::Instant;

use crate::app::{AppState, PROCESS_HISTORY_LEN};
use crate::ui::design;

const HISTORY_WINDOW_SECS: f64 = PROCESS_HISTORY_LEN as f64;

pub fn render(frame: &mut ratatui::Frame, state: &AppState, pid: u32, confirm_kill: bool) {
    let area = design::centered_rect(
        frame.area(),
        design::ModalSize::Percent {
            width: 70,
            height: 70,
        },
    );
    frame.render_widget(Clear, area); // clear background

    let block = Block::default()
        .title(" Process Detail ")
        .borders(Borders::ALL)
        .border_style(design::border_focus());
    frame.render_widget(block.clone(), area);

    let inner = block.inner(area);
    let layout = build_layout(inner);

    // Metadata
    render_metadata(frame, layout[0], state, pid);

    // Charts
    if layout[1].height >= 5 {
        render_charts(frame, layout[1], state, pid);
    }

    // Footer
    render_footer(frame, layout[2], state, pid, confirm_kill);
}

fn build_layout(area: Rect) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // metadata
            Constraint::Min(5),    // charts
            Constraint::Length(3), // footer
        ])
        .split(area)
}

fn render_metadata(frame: &mut ratatui::Frame, area: Rect, state: &AppState, pid: u32) {
    let process_row = find_process(state, pid);
    let (name, user, threads, status, exe_path, oom_score) = if let Some(process) = process_row {
        (
            process.name.clone(),
            process.user.clone(),
            process.threads,
            process.status,
            process.exe_path.clone(),
            process.oom_score,
        )
    } else {
        ("(process ended)".into(), "?".into(), 0, '?', None, None)
    };

    let status_description = match status {
        'R' => "running",
        'S' => "sleeping",
        'D' => "disk sleep",
        'T' => "stopped",
        'Z' => "zombie",
        _ => "unknown",
    };

    let lines = vec![
        Line::from(vec![
            Span::styled(format!("PID: {pid} "), design::strong()),
            Span::styled(format!("| Name: {name} "), design::body()),
        ]),
        Line::from(vec![
            Span::styled(format!("User: {user} "), design::body()),
            Span::styled("| ", design::dim()),
            Span::styled(format!("Threads: {threads} "), design::body()),
            Span::styled("| ", design::dim()),
            Span::styled(
                format!("Status: {status} ({status_description}) "),
                design::body(),
            ),
            Span::styled("| ", design::dim()),
            Span::styled(
                format!(
                    "OOM score: {}",
                    oom_score.map_or_else(|| "-".to_string(), |score| score.to_string())
                ),
                design::body(),
            ),
        ]),
        if let Some(ref exe) = exe_path {
            Line::from(vec![
                Span::styled("Exec: ", design::dim()),
                Span::styled(exe.clone(), design::body()),
            ])
        } else {
            Line::from("")
        },
    ];

    let paragraph = Paragraph::new(Text::from(lines));
    frame.render_widget(paragraph, area);
}

fn render_charts(frame: &mut ratatui::Frame, area: Rect, state: &AppState, pid: u32) {
    let parts = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .spacing(2)
        .split(area);

    let start = state.start_time;
    let x_max = start.elapsed().as_secs_f64().max(HISTORY_WINDOW_SECS);
    let x_bounds = [x_max - HISTORY_WINDOW_SECS, x_max];

    let history = state.process_history.get(&pid);
    let to_points = |series: Option<&VecDeque<(Instant, u64)>>| -> Vec<(f64, f64)> {
        series
            .into_iter()
            .flatten()
            .map(|(at, bytes)| (at.duration_since(start).as_secs_f64(), *bytes as f64))
            .collect()
    };
    let ram_points = to_points(history.map(|process_history| &process_history.rss_history));
    let swap_points = to_points(history.map(|process_history| &process_history.swap_history));

    frame.render_widget(
        history_chart(
            " RAM History ",
            "RAM",
            design::ram_series(),
            &ram_points,
            x_bounds,
        ),
        parts[0],
    );
    frame.render_widget(
        history_chart(
            " Swap History ",
            "Swap",
            design::process_swap_series(),
            &swap_points,
            x_bounds,
        ),
        parts[1],
    );
}

fn history_chart<'a>(
    title: &'a str,
    name: &'a str,
    series_style: Style,
    points: &'a [(f64, f64)],
    x_bounds: [f64; 2],
) -> Chart<'a> {
    let dim_style = design::dim();
    let y_max = y_axis_max(points);
    let dataset = Dataset::default()
        .name(name)
        .marker(symbols::Marker::Braille)
        .graph_type(GraphType::Line)
        .style(series_style)
        .data(points);

    Chart::new(vec![dataset])
        .block(Block::bordered().title(title))
        .x_axis(
            Axis::default()
                .style(dim_style)
                .bounds(x_bounds)
                .labels(vec![
                    Span::styled("-15m", dim_style),
                    Span::styled("now", dim_style),
                ]),
        )
        .y_axis(
            Axis::default()
                .style(dim_style)
                .bounds([0.0, y_max])
                .labels(vec![
                    Span::styled(human_bytes::human_bytes(0.0), dim_style),
                    Span::styled(human_bytes::human_bytes(y_max / 2.0), dim_style),
                    Span::styled(human_bytes::human_bytes(y_max), dim_style),
                ]),
        )
}

fn y_axis_max(points: &[(f64, f64)]) -> f64 {
    points.iter().map(|(_, bytes)| *bytes).fold(1.0, f64::max) * 1.1
}

fn render_footer(
    frame: &mut ratatui::Frame,
    area: Rect,
    state: &AppState,
    pid: u32,
    confirm_kill: bool,
) {
    let process_row = find_process(state, pid);
    let swap_rate = process_row.and_then(|_| state.process_swap_rate(pid));
    let (rss, swap) = if let Some(process) = process_row {
        (process.rss, process.swap)
    } else {
        (0, 0)
    };

    let lines = if confirm_kill {
        vec![Line::from(vec![
            Span::styled(format!(" Kill PID {pid}? "), design::danger()),
            design::key_span("y"),
            design::description_span(" yes  "),
            design::key_span("n"),
            design::description_span(" no  "),
            design::key_span("Esc"),
            design::description_span(" cancel"),
        ])]
    } else {
        vec![
            Line::from(vec![
                Span::styled(" Current: ", design::dim()),
                Span::styled(
                    format!("RSS {} ", design::format_bytes(rss)),
                    design::body(),
                ),
                Span::styled("| ", design::dim()),
                Span::styled(
                    format!("Swap {} ", design::format_bytes(swap)),
                    design::body(),
                ),
                Span::styled(
                    format!("({})", design::format_rate(swap_rate)),
                    design::rate(swap_rate),
                ),
            ]),
            Line::from(vec![
                design::key_span("k"),
                design::description_span(" kill  "),
                design::key_span("Esc/q"),
                design::description_span(" back"),
            ]),
            Line::from(""), // bottom margin
        ]
    };

    let paragraph = Paragraph::new(Text::from(lines));
    frame.render_widget(paragraph, area);
}

fn find_process(state: &AppState, pid: u32) -> Option<&crate::platform::ProcessRow> {
    state.processes().iter().find(|process| process.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn y_axis_max_never_clips_the_peak() {
        let points = [(0.0, 0.0), (1.0, 10.0), (2.0, 100.0)];
        assert!(y_axis_max(&points) >= 100.0);
    }

    #[test]
    fn y_axis_max_of_empty_series_is_positive() {
        assert!(y_axis_max(&[]) > 0.0);
    }
}
