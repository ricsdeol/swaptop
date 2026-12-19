use std::time::Duration;

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::actions::OpStatus;
use crate::app::AppState;
use crate::ui::design;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let keys: &[(&str, &str)] = &[("q", "quit"), ("Tab", "next tab"), ("1-3", "switch tab")];

    let mut spans: Vec<Span> = keys
        .iter()
        .flat_map(|(key, description)| {
            [
                design::key_span(key),
                design::description_span(&format!(" {description}  ")),
            ]
        })
        .collect();

    if state.collect_in_progress {
        spans.push(Span::styled(" ⟳ ", Style::default().fg(Color::Yellow)));
    } else if state.last_collect_completed.elapsed() >= Duration::from_secs(3) {
        spans.push(Span::styled(
            " ⚠ stale ",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }

    if let Some(running) = &state.device_op
        && running.operation.status == OpStatus::Running
    {
        let elapsed = running.started.elapsed().as_secs();
        let device_op_label = match running.operation.kind {
            crate::actions::DeviceOpKind::On => "swapon",
            crate::actions::DeviceOpKind::Off => "swapoff",
            crate::actions::DeviceOpKind::OffAndDelete => "swapoff+rm",
            crate::actions::DeviceOpKind::DeleteOnly => "rm",
            crate::actions::DeviceOpKind::Reset => "reset",
        };
        spans.push(Span::styled(
            format!(" {device_op_label} ({elapsed}s) "),
            Style::default().fg(Color::Yellow),
        ));
    }

    if let Some((error, _)) = &state.error_message {
        spans.push(Span::styled(
            format!("  ⚠ {error}"),
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_helpers::make_caps;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn statusbar_lists_only_keys_that_exist() {
        let state = AppState::new(make_caps(), false);
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| render(frame, frame.area(), &state))
            .unwrap();

        let line: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(
            line.trim_end(),
            " q  quit   Tab  next tab   1-3  switch tab"
        );
    }
}
