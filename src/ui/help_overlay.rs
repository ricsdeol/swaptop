use ratatui::{
    Frame,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Padding, Paragraph},
};

use crate::app::Tab;
use crate::help::{self, CONTENT_WIDTH, HelpLine, KEY_COLUMN, TERM_COLUMN};
use crate::ui::design;

/// Borders and one column of padding on each side.
const FRAME_WIDTH: u16 = 4;
/// Top and bottom border.
const FRAME_HEIGHT: u16 = 2;
/// Rows left free above and below, so the tab bar and the footer stay visible when they fit.
const MARGIN_ROWS: u16 = 2;

fn styled_row(line: &HelpLine) -> Line<'static> {
    match line {
        HelpLine::Heading(text) => Line::styled((*text).to_string(), design::accent()),
        HelpLine::Blank => Line::default(),
        HelpLine::Key { label, description } => Line::from(vec![
            Span::styled(format!("{label:<KEY_COLUMN$}"), design::highlight()),
            Span::styled((*description).to_string(), design::body()),
        ]),
        HelpLine::Definition { term, text } => Line::from(vec![
            Span::styled(
                format!("{:<TERM_COLUMN$}", term.unwrap_or_default()),
                design::strong(),
            ),
            Span::styled(text.clone(), design::body()),
        ]),
    }
}

/// Drawn on the whole frame: the content area is empty on a small terminal.
pub fn render(frame: &mut Frame, tab: Tab, scroll: usize) {
    let rows = help::lines(tab);
    let area = design::centered_rect(
        frame.area(),
        design::ModalSize::Fixed {
            width: u16::try_from(CONTENT_WIDTH).unwrap_or(u16::MAX) + FRAME_WIDTH,
            height: u16::try_from(rows.len())
                .unwrap_or(u16::MAX)
                .saturating_add(FRAME_HEIGHT)
                .min(
                    frame
                        .area()
                        .height
                        .saturating_sub(MARGIN_ROWS)
                        .max(FRAME_HEIGHT),
                ),
        },
    );
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            format!(" Help \u{b7} {} ", help::title(tab)),
            design::accent(),
        ))
        .title_bottom(
            Line::from(vec![
                design::key_span("Esc"),
                design::description_span(" close  "),
                design::key_span("j/k"),
                design::description_span(" scroll "),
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
