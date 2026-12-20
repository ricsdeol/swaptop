use std::time::Duration;

use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::actions::OpStatus;
use crate::app::{AppState, Overlay, Tab};
use crate::ui::{design, devices, processes, tuning};

pub type Hint = (&'static str, &'static str);

const GLOBAL_HINTS: &[Hint] = &[("q", "quit"), ("Tab", "next tab"), ("1-4", "switch tab")];

const MAX_HINT_ROWS: u16 = 2;
const HINT_SEPARATOR: &str = "  ";

/// Spans that stay on one row, plus the separator width a row end does not need.
struct Chunk {
    spans: Vec<Span<'static>>,
    trailing_separator: usize,
}

fn hint_chunk((key, description): &Hint) -> Chunk {
    Chunk {
        spans: vec![
            design::key_span(key),
            design::description_span(&format!(" {description}{HINT_SEPARATOR}")),
        ],
        trailing_separator: HINT_SEPARATOR.len(),
    }
}

fn status_chunk(text: String, style: Style) -> Chunk {
    Chunk {
        spans: vec![Span::styled(text, style)],
        trailing_separator: 0,
    }
}

/// A message wider than the bar is cut into one chunk per row.
fn status_chunks(state: &AppState, width: u16) -> Vec<Chunk> {
    let mut chunks = Vec::new();

    if state.collect_in_progress {
        chunks.push(status_chunk(" ⟳ ".into(), design::warning()));
    } else if state.last_collect_completed.elapsed() >= Duration::from_secs(3) {
        chunks.push(status_chunk(" ⚠ stale ".into(), design::danger_strong()));
    }

    if let Some(running) = &state.device_op
        && running.operation.status == OpStatus::Running
    {
        let elapsed = running.started.elapsed().as_secs();
        chunks.push(status_chunk(
            format!(" {} ({elapsed}s) ", running.operation.kind.command_label()),
            design::warning(),
        ));
    }

    if let Some((error, _)) = &state.error_message {
        let message: Vec<char> = format!("  ⚠ {error}").chars().collect();
        for piece in message.chunks(usize::from(width.max(1))) {
            chunks.push(status_chunk(
                piece.iter().collect(),
                design::danger_strong(),
            ));
        }
    }
    chunks
}

fn wrap(chunks: Vec<Chunk>, width: u16) -> Vec<Vec<Span<'static>>> {
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut row_width = 0;
    for chunk in chunks {
        let chunk_width: usize = chunk.spans.iter().map(Span::width).sum();
        let needed = chunk_width.saturating_sub(chunk.trailing_separator);
        if row_width > 0 && row_width + needed > usize::from(width) {
            rows.push(Vec::new());
            row_width = 0;
        }
        row_width += chunk_width;
        if let Some(row) = rows.last_mut() {
            row.extend(chunk.spans);
        }
    }
    rows
}

/// Tab hints first, then the global ones and the status, wrapped only when the width
/// requires it. When `max_rows` is not enough, tab hints are dropped first, then the
/// global ones, so the status and `q quit` stay visible.
fn hint_rows(state: &AppState, width: u16, max_rows: u16) -> Vec<Vec<Span<'static>>> {
    let tab_hints = match (state.active_tab, &state.overlay) {
        (_, overlay)
            if !matches!(
                overlay,
                Overlay::None | Overlay::Filter | Overlay::TuningEdit(_)
            ) =>
        {
            &[][..]
        }
        (Tab::Overview, _) => &[][..],
        (Tab::Processes, _) => processes::hints(state),
        (Tab::Devices, _) => devices::hints(),
        (Tab::Tuning, _) => tuning::hints(state),
    };

    let max_rows = usize::from(max_rows.clamp(1, MAX_HINT_ROWS));
    for kept in (0..=tab_hints.len()).rev() {
        let chunks = tab_hints[..kept]
            .iter()
            .chain(GLOBAL_HINTS)
            .map(hint_chunk)
            .chain(status_chunks(state, width))
            .collect();
        let rows = wrap(chunks, width);
        if rows.len() <= max_rows {
            return rows;
        }
    }
    let chunks = status_chunks(state, width)
        .into_iter()
        .chain(GLOBAL_HINTS.iter().map(hint_chunk))
        .collect();
    let mut rows = wrap(chunks, width);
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
            " q  quit   Tab  next tab   1-4  switch tab"
        );
    }
}
