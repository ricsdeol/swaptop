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

pub type Hint = (&'static str, &'static str);

const GLOBAL_HINTS: &[Hint] = &[("q", "quit"), ("Tab", "next tab"), ("1-3", "switch tab")];

const MAX_HINT_ROWS: u16 = 2;
const HINT_SEPARATOR: &str = "  ";

fn hint_chunk((key, description): &Hint) -> Vec<Span<'static>> {
    vec![
        design::key_span(key),
        design::description_span(&format!(" {description}{HINT_SEPARATOR}")),
    ]
}

fn status_chunks(state: &AppState) -> Vec<Vec<Span<'static>>> {
    let mut chunks = Vec::new();

    if state.collect_in_progress {
        chunks.push(vec![Span::styled(" ⟳ ", design::warning())]);
    } else if state.last_collect_completed.elapsed() >= Duration::from_secs(3) {
        chunks.push(vec![Span::styled(" ⚠ stale ", design::danger_strong())]);
    }

    if let Some(running) = &state.device_op
        && running.operation.status == OpStatus::Running
    {
        let elapsed = running.started.elapsed().as_secs();
        chunks.push(vec![Span::styled(
            format!(" {} ({elapsed}s) ", running.operation.kind.command_label()),
            design::warning(),
        )]);
    }

    if let Some((error, _)) = &state.error_message {
        chunks.push(vec![Span::styled(
            format!("  ⚠ {error}"),
            design::danger_strong(),
        )]);
    }
    chunks
}

fn wrap(chunks: Vec<Vec<Span<'static>>>, width: u16) -> Vec<Vec<Span<'static>>> {
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut row_width = 0;
    for chunk in chunks {
        let chunk_width: usize = chunk.iter().map(Span::width).sum();
        let trailing_separator = HINT_SEPARATOR.len();
        if row_width > 0
            && row_width + chunk_width.saturating_sub(trailing_separator) > usize::from(width)
        {
            rows.push(Vec::new());
            row_width = 0;
        }
        row_width += chunk_width;
        if let Some(row) = rows.last_mut() {
            row.extend(chunk);
        }
    }
    rows
}

/// Tab hints first, then the global ones and the status, wrapped only when the width
/// requires it. When `max_rows` is not enough, tab hints are dropped before the global
/// ones, so `q quit` stays visible.
fn hint_rows(state: &AppState, width: u16, max_rows: u16) -> Vec<Vec<Span<'static>>> {
    let tab_hints = match state.active_tab {
        Tab::Overview => &[][..],
        Tab::Processes => processes::hints(state),
        Tab::Devices => devices::hints(),
    };

    let max_rows = usize::from(max_rows.clamp(1, MAX_HINT_ROWS));
    let mut rows = Vec::new();
    for kept in (0..=tab_hints.len()).rev() {
        let chunks = tab_hints[..kept]
            .iter()
            .chain(GLOBAL_HINTS)
            .map(hint_chunk)
            .chain(status_chunks(state))
            .collect();
        rows = wrap(chunks, width);
        if rows.len() <= max_rows {
            break;
        }
    }
    rows.truncate(max_rows);
    rows
}

/// `room` is how many rows the layout can spare for the bar.
pub fn height(state: &AppState, width: u16, room: u16) -> u16 {
    u16::try_from(hint_rows(state, width, room).len()).unwrap_or(MAX_HINT_ROWS)
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let lines: Vec<Line> = hint_rows(state, area.width, area.height)
        .into_iter()
        .map(Line::from)
        .collect();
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
