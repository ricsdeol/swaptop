use std::time::Duration;

use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::actions::OpStatus;
use crate::app::{AppState, Tab};
use crate::ui::{design, devices, processes};

/// One shortcut shown in the footer: the key badge and what it does.
pub type Hint = (&'static str, &'static str);

const GLOBAL_HINTS: &[Hint] = &[("q", "quit"), ("Tab", "next tab"), ("1-3", "switch tab")];

const MAX_HINT_ROWS: u16 = 3;

/// Tab hints first, then the global ones, wrapped only when the width requires it.
fn hint_rows(state: &AppState, width: u16) -> Vec<Vec<Span<'static>>> {
    let tab_hints = match state.active_tab {
        Tab::Overview => &[][..],
        Tab::Processes => processes::hints(state),
        Tab::Devices => devices::hints(),
    };

    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut row_width = 0;
    for (key, description) in tab_hints.iter().chain(GLOBAL_HINTS) {
        let hint = [
            design::key_span(key),
            design::description_span(&format!(" {description}  ")),
        ];
        let hint_width: usize = hint.iter().map(Span::width).sum();
        if row_width > 0 && row_width + hint_width > usize::from(width) {
            rows.push(Vec::new());
            row_width = 0;
        }
        row_width += hint_width;
        if let Some(row) = rows.last_mut() {
            row.extend(hint);
        }
    }
    rows
}

pub fn height(state: &AppState, width: u16) -> u16 {
    let rows = u16::try_from(hint_rows(state, width).len()).unwrap_or(MAX_HINT_ROWS);
    rows.clamp(1, MAX_HINT_ROWS)
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let mut rows = hint_rows(state, area.width);
    let mut status = Vec::new();

    if state.collect_in_progress {
        status.push(Span::styled(" ⟳ ", design::warning()));
    } else if state.last_collect_completed.elapsed() >= Duration::from_secs(3) {
        status.push(Span::styled(" ⚠ stale ", design::danger_strong()));
    }

    if let Some(running) = &state.device_op
        && running.operation.status == OpStatus::Running
    {
        let elapsed = running.started.elapsed().as_secs();
        status.push(Span::styled(
            format!(" {} ({elapsed}s) ", running.operation.kind.command_label()),
            design::warning(),
        ));
    }

    if let Some((error, _)) = &state.error_message {
        status.push(Span::styled(
            format!("  ⚠ {error}"),
            design::danger_strong(),
        ));
    }

    if let Some(last_row) = rows.last_mut() {
        last_row.extend(status);
    }
    let lines: Vec<Line> = rows.into_iter().map(Line::from).collect();
    frame.render_widget(Paragraph::new(lines), area);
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
