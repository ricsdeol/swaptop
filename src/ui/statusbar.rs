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
use crate::ui::{design, devices, overview, processes, tuning};

pub type Hint = (&'static str, &'static str);

/// The footer closes with these, so `? help` is always the last one. The rest of the
/// shortcuts, `Tab` and the tab digits included, are in the help.
const CLOSING_HINTS: &[Hint] = &[("q", "quit"), ("?", "help")];
const HELP_HINTS: &[Hint] = &[("j/k", "scroll"), ("Esc/?", "close")];
const EXPLAIN_HINTS: &[Hint] = &[("j/k", "scroll"), ("Esc/i", "close")];

pub(super) const MAX_HINT_ROWS: u16 = 2;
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

/// The hints that give way first on a narrow terminal, and the ones that stay. Only the
/// plain screen offers `q` and `?`: the filter types them, and the modals own the keyboard.
fn hint_sets(state: &AppState) -> (&'static [Hint], &'static [Hint]) {
    match &state.overlay {
        Overlay::None => {
            let tab_hints = match state.active_tab {
                Tab::Overview => overview::hints(),
                Tab::Processes => processes::hints(state),
                Tab::Devices => devices::hints(),
                Tab::Tuning => tuning::hints(state),
            };
            (tab_hints, CLOSING_HINTS)
        }
        Overlay::Filter => (&[], processes::filter_hints()),
        Overlay::TuningEdit(_) => (&[], tuning::hints(state)),
        Overlay::Help { .. } => (&[], HELP_HINTS),
        Overlay::Explain { .. } => (&[], EXPLAIN_HINTS),
        Overlay::ConfirmDeviceOp(_)
        | Overlay::ConfirmOffDelete(_)
        | Overlay::CreateSwap(_)
        | Overlay::ProcessDetail { .. } => (&[], &[]),
    }
}

/// Tab hints first, then the closing ones and the status, wrapped only when the width
/// requires it. When `max_rows` is not enough, tab hints are dropped first, so the status
/// and `q quit  ? help` stay visible.
fn hint_rows(state: &AppState, width: u16, max_rows: u16) -> Vec<Vec<Span<'static>>> {
    let (tab_hints, closing_hints) = hint_sets(state);

    let max_rows = usize::from(max_rows.clamp(1, MAX_HINT_ROWS));
    for kept in (0..=tab_hints.len()).rev() {
        let chunks = tab_hints[..kept]
            .iter()
            .chain(closing_hints)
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
        .chain(closing_hints.iter().map(hint_chunk))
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
    use crate::help::{Scope, bindings};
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
            " j/k  panel   i  explain   q  quit   ?  help"
        );
    }

    fn tokens(label: &str) -> Vec<&str> {
        label
            .split([' ', '/'])
            .filter(|token| !token.is_empty())
            .collect()
    }

    fn documented_tokens(scopes: &[Scope]) -> Vec<&'static str> {
        scopes
            .iter()
            .flat_map(|scope| bindings(*scope))
            .flat_map(|binding| tokens(binding.label))
            .collect()
    }

    #[test]
    fn every_footer_key_is_in_the_key_table_of_its_scope() {
        let cases = [
            (
                Tab::Overview,
                Overlay::None,
                vec![Scope::Global, Scope::Overview],
            ),
            (
                Tab::Processes,
                Overlay::None,
                vec![Scope::Global, Scope::Processes],
            ),
            (
                Tab::Devices,
                Overlay::None,
                vec![Scope::Global, Scope::Devices],
            ),
            (Tab::Processes, Overlay::Filter, vec![Scope::Filter]),
            (
                Tab::Overview,
                Overlay::Help { scroll: 0 },
                vec![Scope::Help],
            ),
            (
                Tab::Overview,
                Overlay::Explain {
                    target: crate::app::ExplainTarget::Panel(crate::app::OverviewPanel::Ram),
                    scroll: 0,
                },
                vec![Scope::Explain],
            ),
            (
                Tab::Tuning,
                Overlay::None,
                vec![Scope::Global, Scope::Tuning],
            ),
            (
                Tab::Tuning,
                Overlay::TuningEdit(String::new()),
                vec![Scope::TuningEdit],
            ),
        ];
        for (tab, overlay, scopes) in cases {
            let mut state = AppState::new(make_caps(), false);
            state.active_tab = tab;
            state.overlay = overlay;
            let documented = documented_tokens(&scopes);
            let (tab_hints, closing_hints) = hint_sets(&state);

            for (key, _) in tab_hints.iter().chain(closing_hints) {
                for token in tokens(key) {
                    assert!(
                        documented.contains(&token),
                        "{tab:?} {:?}: the footer shows {key:?} but no entry of {scopes:?} in \
                         KEY_BINDINGS has {token:?} in its label",
                        state.overlay
                    );
                }
            }
        }
    }

    #[test]
    fn the_plain_screen_footer_has_at_most_five_hints_and_ends_with_help() {
        for tab in [Tab::Overview, Tab::Processes, Tab::Devices, Tab::Tuning] {
            let mut state = AppState::new(make_caps(), false);
            state.active_tab = tab;
            let (tab_hints, closing_hints) = hint_sets(&state);

            let all: Vec<_> = tab_hints.iter().chain(closing_hints).collect();

            assert!(all.len() <= 5, "{tab:?}: {all:?}");
            assert_eq!(all.last(), Some(&&("?", "help")), "{tab:?}");
        }
    }
}
