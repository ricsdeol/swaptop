use ratatui::{
    Frame,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Padding, Paragraph},
};

use crate::app::explain::{Explanation, explain};
use crate::app::{AppState, ExplainTarget};
use crate::help::wrap;
use crate::ui::{design, health};

const POPOVER_WIDTH: u16 = 66;
/// Borders and one column of padding on each side.
const FRAME_WIDTH: u16 = 4;
const FRAME_HEIGHT: u16 = 2;

fn paragraph_rows(text: &str, width: usize, style: ratatui::style::Style) -> Vec<Line<'static>> {
    wrap(text, width)
        .into_iter()
        .map(|row| Line::styled(row, style))
        .collect()
}

fn explanation_rows(explanation: &Explanation, width: usize) -> Vec<Line<'static>> {
    let mut rows: Vec<Line<'static>> = explanation
        .meaning
        .iter()
        .flat_map(|paragraph| paragraph_rows(paragraph, width, design::body()))
        .collect();
    if !rows.is_empty() {
        rows.push(Line::default());
    }

    let level_style = design::pressure_level(explanation.assessment.level);
    let marker = format!("{} ", health::symbol(explanation.assessment.level));
    let indent = marker.chars().count();
    let assessment = wrap(
        &explanation.assessment.text,
        width.saturating_sub(indent).max(1),
    );
    for (position, row) in assessment.into_iter().enumerate() {
        let lead = if position == 0 {
            marker.clone()
        } else {
            " ".repeat(indent)
        };
        rows.push(Line::from(vec![
            Span::styled(lead, level_style),
            Span::styled(row, design::body()),
        ]));
    }

    rows.push(Line::default());
    let source = format!("Source: {}", explanation.source);
    rows.extend(paragraph_rows(&source, width, design::dim()));
    rows
}

/// Drawn on the whole frame: the content area is empty on a small terminal.
pub fn render(frame: &mut Frame, state: &AppState, target: &ExplainTarget) {
    let explanation = explain(state, target);
    let width = POPOVER_WIDTH.min(frame.area().width);
    let text_width = usize::from(width.saturating_sub(FRAME_WIDTH)).max(1);
    let rows = explanation_rows(&explanation, text_width);
    let height = u16::try_from(rows.len())
        .unwrap_or(u16::MAX)
        .saturating_add(FRAME_HEIGHT);
    let area = design::centered_rect(frame.area(), design::ModalSize::Fixed { width, height });
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            format!(" {} ", explanation.title),
            design::accent(),
        ))
        .title_bottom(
            Line::from(vec![
                design::key_span("Esc"),
                design::description_span(" close "),
            ])
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(design::border_focus())
        .padding(Padding::horizontal(1));
    frame.render_widget(Paragraph::new(rows).block(block), area);
}
