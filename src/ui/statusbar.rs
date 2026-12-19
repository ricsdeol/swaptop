use std::time::Duration;

use ratatui::{
    Frame,
    layout::Rect,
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
        spans.push(Span::styled(" ⟳ ", design::warning()));
    } else if state.last_collect_completed.elapsed() >= Duration::from_secs(3) {
        spans.push(Span::styled(" ⚠ stale ", design::danger_strong()));
    }

    if let Some(running) = &state.device_op
        && running.operation.status == OpStatus::Running
    {
        let elapsed = running.started.elapsed().as_secs();
        spans.push(Span::styled(
            format!(" {} ({elapsed}s) ", running.operation.kind.command_label()),
            design::warning(),
        ));
    }

    if let Some((error, _)) = &state.error_message {
        spans.push(Span::styled(
            format!("  ⚠ {error}"),
            design::danger_strong(),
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
