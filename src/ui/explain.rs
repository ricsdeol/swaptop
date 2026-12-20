use ratatui::{
    Frame,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Padding, Paragraph},
};

use crate::app::explain::{ExplainRow, TEXT_WIDTH, explain};
use crate::app::{AppState, ExplainTarget};
use crate::ui::{design, health};

/// Borders and one column of padding on each side.
const FRAME_WIDTH: u16 = 4;
const FRAME_HEIGHT: u16 = 2;
/// Rows left free above and below, so the tab bar and the footer stay visible when they fit.
const MARGIN_ROWS: u16 = 2;

fn styled_row(row: &ExplainRow) -> Line<'static> {
    match row {
        ExplainRow::Text(text) => Line::styled(text.clone(), design::body()),
        ExplainRow::Source(text) => Line::styled(text.clone(), design::dim()),
        ExplainRow::Heading(text) => Line::styled((*text).to_string(), design::accent()),
        ExplainRow::Blank => Line::default(),
        ExplainRow::Verdict { level, lead, text } => {
            let marker = if *lead {
                format!("{} ", health::symbol(*level))
            } else {
                "  ".to_string()
            };
            Line::from(vec![
                Span::styled(marker, design::pressure_level(*level)),
                Span::styled(text.clone(), design::body()),
            ])
        }
    }
}

/// Drawn on the whole frame: the content area is empty on a small terminal. It grows to the
/// height of the text and scrolls when the terminal is shorter than that.
pub fn render(frame: &mut Frame, state: &AppState, target: &ExplainTarget, scroll: usize) {
    let explanation = explain(state, target);
    let rows = explanation.rows(TEXT_WIDTH);
    let width = u16::try_from(TEXT_WIDTH).unwrap_or(u16::MAX) + FRAME_WIDTH;
    let wanted = u16::try_from(rows.len())
        .unwrap_or(u16::MAX)
        .saturating_add(FRAME_HEIGHT);
    let height = wanted.min(
        frame
            .area()
            .height
            .saturating_sub(MARGIN_ROWS)
            .max(FRAME_HEIGHT),
    );
    let area = design::centered_rect(frame.area(), design::ModalSize::Fixed { width, height });
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            format!(" {} ", explanation.title),
            design::accent(),
        ))
        .title_bottom(
            Line::from(vec![
                design::key_span("j/k"),
                design::description_span(" scroll  "),
                design::key_span("Esc"),
                design::description_span(" close "),
            ])
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(design::border_focus())
        .padding(Padding::horizontal(1));
    let paragraph = Paragraph::new(rows.iter().map(styled_row).collect::<Vec<_>>())
        .scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0))
        .block(block);
    frame.render_widget(paragraph, area);
}
