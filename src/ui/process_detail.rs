use human_bytes::human_bytes;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols,
    text::{Line, Span, Text},
    widgets::{Axis, Block, Borders, Chart, Clear, Dataset, GraphType, Paragraph},
};

use std::collections::VecDeque;
use std::time::Instant;

use crate::app::{AppState, PROCESS_HISTORY_LEN};

const HISTORY_WINDOW_SECS: f64 = PROCESS_HISTORY_LEN as f64;

pub fn render(frame: &mut ratatui::Frame, state: &AppState) {
    let area = centered_rect(70, 70, frame.area());
    frame.render_widget(Clear, area); // clear background

    let block = Block::default()
        .title(" Process Detail ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    frame.render_widget(block.clone(), area);

    let inner = block.inner(area);
    let layout = build_layout(inner);

    let pid = state.selected_process_detail.unwrap_or(0);

    // Metadata
    render_metadata(frame, layout[0], state, pid);

    // Charts
    if layout[1].height >= 5 {
        render_charts(frame, layout[1], state, pid);
    }

    // Footer
    render_footer(frame, layout[2], state, pid);
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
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
    let (name, user, threads, status, exe_path) = if let Some(process) = process_row {
        (
            process.name.clone(),
            process.user.clone(),
            process.threads,
            process.status,
            process.exe_path.clone(),
        )
    } else {
        ("(process ended)".into(), "?".into(), 0, '?', None)
    };

    let status_desc = match status {
        'R' => "running",
        'S' => "sleeping",
        'D' => "disk sleep",
        'T' => "stopped",
        'Z' => "zombie",
        _ => "unknown",
    };

    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("PID: {pid} "),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("| Name: {name} "),
                Style::default().fg(Color::White),
            ),
        ]),
        Line::from(vec![
            Span::styled(format!("User: {user} "), Style::default().fg(Color::White)),
            Span::styled("| ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("Threads: {threads} "),
                Style::default().fg(Color::White),
            ),
            Span::styled("| ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("Status: {status} ({status_desc})"),
                Style::default().fg(Color::White),
            ),
        ]),
        if let Some(ref exe) = exe_path {
            Line::from(vec![
                Span::styled("Exec: ", Style::default().fg(Color::DarkGray)),
                Span::styled(exe.clone(), Style::default().fg(Color::White)),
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
        history_chart(" RAM History ", "RAM", Color::Cyan, &ram_points, x_bounds),
        parts[0],
    );
    frame.render_widget(
        history_chart(
            " Swap History ",
            "Swap",
            Color::Magenta,
            &swap_points,
            x_bounds,
        ),
        parts[1],
    );
}

fn history_chart<'a>(
    title: &'a str,
    name: &'a str,
    color: Color,
    points: &'a [(f64, f64)],
    x_bounds: [f64; 2],
) -> Chart<'a> {
    let dim_style = Style::default().fg(Color::DarkGray);
    let y_max = y_axis_max(points);
    let dataset = Dataset::default()
        .name(name)
        .marker(symbols::Marker::Braille)
        .graph_type(GraphType::Line)
        .style(Style::default().fg(color))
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
                    Span::styled(human_bytes(0.0), dim_style),
                    Span::styled(human_bytes(y_max / 2.0), dim_style),
                    Span::styled(human_bytes(y_max), dim_style),
                ]),
        )
}

fn y_axis_max(points: &[(f64, f64)]) -> f64 {
    points.iter().map(|(_, bytes)| *bytes).fold(1.0, f64::max) * 1.1
}

fn render_footer(frame: &mut ratatui::Frame, area: Rect, state: &AppState, pid: u32) {
    let process_row = find_process(state, pid);
    let (rss, swap) = if let Some(process) = process_row {
        (process.rss, process.swap)
    } else {
        (0, 0)
    };

    let lines = if state.process_detail_confirm_kill {
        vec![Line::from(vec![
            Span::styled(
                format!(" Kill PID {pid}? "),
                Style::default().fg(Color::Red),
            ),
            Span::styled(
                "[y]",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("es / ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                "[n]",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("o / ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                "[Esc]",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" cancel", Style::default().fg(Color::DarkGray)),
        ])]
    } else {
        vec![
            Line::from(vec![
                Span::styled(" Current: ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    format!("RSS {} ", human_bytes(rss as f64)),
                    Style::default().fg(Color::White),
                ),
                Span::styled("| ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    format!("Swap {}", human_bytes(swap as f64)),
                    Style::default().fg(Color::White),
                ),
            ]),
            Line::from(vec![
                Span::styled(
                    " [k]",
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" kill  ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    "[Esc/q]",
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" back", Style::default().fg(Color::DarkGray)),
            ]),
            Line::from(""), // bottom margin
        ]
    };

    let paragraph = Paragraph::new(Text::from(lines));
    frame.render_widget(paragraph, area);
}

fn find_process(state: &AppState, pid: u32) -> Option<&crate::platform::ProcessRow> {
    state.processes.iter().find(|process| process.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn centered_rect_produces_reasonable_dimensions() {
        let area = Rect::new(0, 0, 100, 40);
        let popup = centered_rect(70, 70, area);
        assert!(popup.width > 0);
        assert!(popup.height > 0);
        assert!(popup.width <= area.width);
        assert!(popup.height <= area.height);
    }

    #[test]
    fn y_axis_max_never_clips_the_peak() {
        let points = [(0.0, 0.0), (1.0, 10.0), (2.0, 100.0)];
        assert!(y_axis_max(&points) >= 100.0);
    }

    #[test]
    fn y_axis_max_of_empty_series_is_positive() {
        assert!(y_axis_max(&[]) > 0.0);
    }

    #[test]
    fn build_layout_splits_into_three_sections() {
        let area = Rect::new(0, 0, 80, 24);
        let layout = build_layout(area);
        assert_eq!(layout.len(), 3);
    }
}
