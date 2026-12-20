use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use crate::app::AppState;
use crate::create_swap::{CreateSwapField, CreateSwapModal, CreateSwapMode, CreationOutcome};
use crate::platform::StepStatus;
use crate::platform::fstab;
use crate::ui::create_swap_hints::{Hint, Severity, wizard_hints};
use crate::ui::design;

const MODAL_WIDTH: u16 = 80;
const MODAL_HEIGHT: u16 = 17;
const PATH_LABEL: &str = "Path:";
const SIZE_LABEL: &str = "Size:";
const PRIORITY_LABEL: &str = "Priority:";
const ACTIVATE_LABEL: &str = "Activate:";
const ON_BOOT_LABEL: &str = "On boot:";
const LABEL_WIDTH: u16 = 9;
const _: () = assert!(
    PATH_LABEL.len() <= LABEL_WIDTH as usize
        && SIZE_LABEL.len() <= LABEL_WIDTH as usize
        && PRIORITY_LABEL.len() <= LABEL_WIDTH as usize
        && ACTIVATE_LABEL.len() <= LABEL_WIDTH as usize
        && ON_BOOT_LABEL.len() <= LABEL_WIDTH as usize,
    "a wizard label is wider than LABEL_WIDTH"
);
const LABEL_GAP: u16 = 1;
const VALUE_COLUMN_OFFSET: u16 = LABEL_WIDTH + LABEL_GAP;
const VALUE_WIDTH: u16 = 30;
const BRACKET_WIDTH: u16 = 1;
const BRACKETED_VALUE_WIDTH: u16 = VALUE_WIDTH + 2 * BRACKET_WIDTH;
/// Gap between the value (or the unit after it) and the hint on its row.
const HINT_GAP: u16 = 2;
/// The column the hints start at: after the bracketed value, a space and the unit of the size row.
const HINT_COLUMN_OFFSET: u16 = VALUE_COLUMN_OFFSET + BRACKETED_VALUE_WIDTH + 1 + 5 + HINT_GAP;
const POPUP_BORDER_CELLS: u16 = 2;
const POPUP_MAX_VISIBLE_ROWS: u16 = 6;

pub fn render(frame: &mut Frame, area: Rect, modal: &CreateSwapModal, state: &AppState) {
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::Fixed {
            width: MODAL_WIDTH,
            height: MODAL_HEIGHT,
        },
    );
    frame.render_widget(Clear, modal_rect);

    match &modal.mode {
        CreateSwapMode::Form { focused_field } => {
            render_form(frame, modal_rect, modal, *focused_field, state);
        }
        CreateSwapMode::Progress { steps, request } => {
            render_progress(frame, modal_rect, &request.path, steps);
        }
        CreateSwapMode::ConfirmActivateOnly {
            path, size_bytes, ..
        } => {
            render_confirm_activate(frame, modal_rect, path, *size_bytes);
        }
    }
}

fn render_form(
    frame: &mut Frame,
    area: Rect,
    modal: &CreateSwapModal,
    focused: CreateSwapField,
    state: &AppState,
) {
    let hints = wizard_hints(modal, focused, state);
    let block = Block::default()
        .title(Span::styled(" New Swap File ", design::accent()))
        .borders(Borders::ALL)
        .border_style(design::border_focus());

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [
        path_row,
        size_row,
        priority_row,
        activate_row,
        on_boot_row,
        fstab_row,
        notes_area,
        submit_row,
        _,
        hint_row,
        _,
    ] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Path
            Constraint::Length(1), // Size + unit
            Constraint::Length(1), // Priority
            Constraint::Length(1), // Activate
            Constraint::Length(1), // On boot
            Constraint::Length(1), // the fstab line On boot adds
            Constraint::Length(NOTES_HEIGHT),
            Constraint::Length(1), // Submit
            Constraint::Length(1), // spacer
            Constraint::Length(1), // validation error or hint
            Constraint::Min(0),
        ])
        .areas(inner);
    for (row, hint) in [
        (path_row, &hints.path),
        (size_row, &hints.size),
        (priority_row, &hints.priority),
    ] {
        render_row_hint(frame, row, hint.as_ref());
    }

    frame.render_widget(
        Paragraph::new(field_line(
            PATH_LABEL,
            modal.path_input.value(),
            focused == CreateSwapField::Path,
        )),
        path_row,
    );
    let size_line = Line::from(vec![
        label_span(SIZE_LABEL),
        Span::raw(" "),
        value_span(modal.size_input.value(), focused == CreateSwapField::Size),
        Span::raw(" "),
        unit_span(
            modal.size_unit.label(),
            focused == CreateSwapField::SizeUnit,
        ),
    ]);
    frame.render_widget(Paragraph::new(size_line), size_row);
    frame.render_widget(
        Paragraph::new(field_line(
            PRIORITY_LABEL,
            modal.priority_input.value(),
            focused == CreateSwapField::Priority,
        )),
        priority_row,
    );

    let checkbox = if modal.activate_after { "[x]" } else { "[ ]" };
    let activate_line = Line::from(vec![
        label_span(ACTIVATE_LABEL),
        Span::raw(" "),
        Span::styled(
            format!("{checkbox} activate after create"),
            if focused == CreateSwapField::ActivateAfter {
                design::key_hint()
            } else {
                design::body()
            },
        ),
    ]);
    frame.render_widget(Paragraph::new(activate_line), activate_row);

    let on_boot_checkbox = if modal.on_boot { "[x]" } else { "[ ]" };
    let on_boot_line = Line::from(vec![
        label_span(ON_BOOT_LABEL),
        Span::raw(" "),
        Span::styled(
            format!("{on_boot_checkbox} add to {}", fstab::SYSTEM_FSTAB),
            if focused == CreateSwapField::OnBoot {
                design::key_hint()
            } else {
                design::body()
            },
        ),
    ]);
    frame.render_widget(Paragraph::new(on_boot_line), on_boot_row);
    if let Some(line) = &hints.fstab_line {
        frame.render_widget(
            Paragraph::new(Span::styled(format!("  + {line}"), design::success())),
            fstab_row,
        );
    }
    let notes: Vec<Line> = hints.notes.iter().map(note_line).collect();
    frame.render_widget(Paragraph::new(notes).wrap(Wrap { trim: false }), notes_area);

    let submit_label = if focused == CreateSwapField::Submit {
        Span::styled(" ▶ [  Create  ] ", design::key_hint())
    } else {
        Span::styled("   [  Create  ] ", design::body())
    };
    frame.render_widget(Paragraph::new(Line::from(submit_label)), submit_row);

    let hint_or_error = if let Some(error) = &modal.validation_error {
        Line::from(Span::styled(format!("  {error}"), design::danger()))
    } else {
        Line::from(Span::styled(
            "  ↑/↓ navigate · Space toggle · Enter submit · Esc cancel",
            design::dim(),
        ))
    };
    frame.render_widget(Paragraph::new(hint_or_error), hint_row);

    let cursor_input: Option<(&tui_input::Input, u16)> = match focused {
        CreateSwapField::Path => Some((&modal.path_input, path_row.y)),
        CreateSwapField::Size => Some((&modal.size_input, size_row.y)),
        CreateSwapField::Priority => Some((&modal.priority_input, priority_row.y)),
        _ => None,
    };
    if let Some((input, row_y)) = cursor_input {
        let visual_column = cursor_column(input).min(VALUE_WIDTH);
        let cursor_x = inner.x + VALUE_COLUMN_OFFSET + BRACKET_WIDTH + visual_column;
        frame.set_cursor_position((cursor_x, row_y));
    }

    if !modal.completions.is_empty() {
        let popup_anchor = Rect::new(
            inner.x + VALUE_COLUMN_OFFSET,
            path_row.y,
            BRACKETED_VALUE_WIDTH,
            1,
        );
        render_completions_popup(
            frame,
            popup_anchor,
            &modal.completions.items,
            modal.completions.selected,
        );
    }
}

const NOTES_HEIGHT: u16 = 3;

fn hint_style(hint: &Hint) -> ratatui::style::Style {
    match hint.severity {
        Severity::Info => design::dim(),
        Severity::Warning => design::warning(),
    }
}

fn note_line(hint: &Hint) -> Line<'static> {
    Line::from(Span::styled(format!("  {}", hint.text), hint_style(hint)))
}

/// The hint of a row, to the right of its field and cut to the room the modal has there.
fn render_row_hint(frame: &mut Frame, row: Rect, hint: Option<&Hint>) {
    let Some(hint) = hint else {
        return;
    };
    let width = row.width.saturating_sub(HINT_COLUMN_OFFSET);
    if width == 0 {
        return;
    }
    let area = Rect::new(row.x + HINT_COLUMN_OFFSET, row.y, width, 1);
    frame.render_widget(
        Paragraph::new(Span::styled(
            truncate_end(&hint.text, usize::from(width)),
            hint_style(hint),
        )),
        area,
    );
}

/// Keeps the start of `text`, marking the cut with `..`.
fn truncate_end(text: &str, max_chars: usize) -> String {
    const MARKER: &str = "..";
    let char_count = text.chars().count();
    if char_count <= max_chars {
        return text.to_string();
    }
    if max_chars <= MARKER.len() {
        return text.chars().take(max_chars).collect();
    }
    let kept: String = text.chars().take(max_chars - MARKER.len()).collect();
    format!("{kept}{MARKER}")
}

fn field_line<'a>(label: &'a str, value: &'a str, focused: bool) -> Line<'a> {
    Line::from(vec![
        label_span(label),
        Span::raw(" "),
        value_span(value, focused),
    ])
}

fn label_span(text: &str) -> Span<'static> {
    let width = usize::from(LABEL_WIDTH);
    Span::styled(format!("{text:<width$}"), design::dim())
}

fn value_span<'a>(text: &'a str, focused: bool) -> Span<'a> {
    let style = if focused {
        design::key_hint()
    } else {
        design::body()
    };
    let padded = format!("[{text:<width$}]", width = usize::from(VALUE_WIDTH));
    Span::styled(padded, style)
}

fn unit_span(text: &str, focused: bool) -> Span<'_> {
    let style = if focused {
        design::key_hint()
    } else {
        design::body()
    };
    Span::styled(format!(" {text} "), style)
}

fn render_progress(
    frame: &mut Frame,
    area: Rect,
    path: &std::path::Path,
    steps: &[crate::create_swap::CreateSwapStep],
) {
    let title = format!(" Creating {} ", path.display());
    let block = Block::default()
        .title(Span::styled(title, design::accent()))
        .borders(Borders::ALL)
        .border_style(design::border_focus());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines: Vec<Line> = steps
        .iter()
        .map(|step| {
            let (icon, icon_style) = match &step.status {
                StepStatus::Pending => ("·", design::dim()),
                StepStatus::Running => ("⏳", design::warning()),
                StepStatus::Done => ("✓", design::success()),
                StepStatus::Error(_) => ("✗", design::danger()),
            };
            let mut spans = vec![
                Span::raw("  "),
                Span::styled(icon.to_string(), icon_style),
                Span::raw("  "),
                Span::styled(step.id.label(), design::body()),
            ];
            if let StepStatus::Error(message) = &step.status {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(message.clone(), design::danger()));
            }
            Line::from(spans)
        })
        .collect();

    let footer = Line::from(Span::styled(
        progress_footer(CreationOutcome::of(steps)),
        design::dim(),
    ));

    let mut full = lines;
    full.push(Line::from(""));
    full.push(footer);

    frame.render_widget(Paragraph::new(full), inner);
}

fn progress_footer(outcome: CreationOutcome) -> &'static str {
    match outcome {
        CreationOutcome::Running => "  Creating the swap file...",
        CreationOutcome::Failed => "  Esc return to form",
        CreationOutcome::Succeeded => "  Esc close",
    }
}

fn render_confirm_activate(frame: &mut Frame, area: Rect, path: &std::path::Path, size_bytes: u64) {
    let block = Block::default()
        .title(Span::styled(
            " Already a swap file ",
            design::warning_strong(),
        ))
        .borders(Borders::ALL)
        .border_style(design::warning());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let pretty_size = design::format_bytes(size_bytes);
    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", path.display()),
            design::body(),
        )),
        Line::from(Span::styled(
            format!("  already contains a {pretty_size} swap area."),
            design::dim(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(" c ", design::key_hint()),
            Span::styled(" activate    ", design::dim()),
            Span::styled(" Esc ", design::key_hint()),
            Span::styled(" cancel", design::dim()),
        ]),
    ];
    frame.render_widget(Paragraph::new(text), inner);
}

fn render_completions_popup(
    frame: &mut Frame,
    anchor: Rect,
    completions: &[String],
    selected_index: Option<usize>,
) {
    if completions.is_empty() {
        return;
    }
    let visible = u16::try_from(completions.len()).map_or(POPUP_MAX_VISIBLE_ROWS, |count| {
        count.min(POPUP_MAX_VISIBLE_ROWS)
    });
    let popup_width = anchor.width;
    let popup_height = visible + POPUP_BORDER_CELLS;
    let popup_y = anchor.y + 1;
    let popup_rect = Rect::new(anchor.x, popup_y, popup_width, popup_height);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(design::dim());

    let items: Vec<Line> = completions
        .iter()
        .take(usize::from(visible))
        .enumerate()
        .map(|(index, path)| {
            let style = if Some(index) == selected_index {
                design::key_hint()
            } else {
                design::body()
            };
            let inside_borders = usize::from(popup_width.saturating_sub(POPUP_BORDER_CELLS));
            Line::styled(truncate_tail(path, inside_borders), style)
        })
        .collect();

    frame.render_widget(Clear, popup_rect);
    frame.render_widget(Paragraph::new(items).block(block), popup_rect);
}

/// Keeps the end of `path`, where the file name is, prefixed by `..` when it was cut.
fn truncate_tail(path: &str, max_chars: usize) -> String {
    const MARKER: &str = "..";
    let char_count = path.chars().count();
    if char_count <= max_chars {
        return path.to_string();
    }
    let marker = if max_chars > MARKER.len() { MARKER } else { "" };
    let kept_chars = max_chars - marker.len();
    let tail: String = path.chars().skip(char_count - kept_chars).collect();
    format!("{marker}{tail}")
}

fn cursor_column(input: &tui_input::Input) -> u16 {
    u16::try_from(input.visual_cursor()).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rstest::rstest;

    fn input_with_cursor(value: &str, cursor: usize) -> tui_input::Input {
        tui_input::Input::new(value.to_string()).with_cursor(cursor)
    }

    #[rstest]
    #[case("/var/swap", 0, 0)]
    #[case("/var/swap", 4, 4)]
    #[case("/var/swap", 9, 9)]
    #[case("", 0, 0)]
    #[case("éé", 0, 0)]
    #[case("éé", 1, 1)]
    #[case("éé", 2, 2)]
    #[case("/home/rené/swap", 11, 11)]
    fn cursor_column_counts_characters_not_bytes(
        #[case] value: &str,
        #[case] cursor: usize,
        #[case] expected_column: u16,
    ) {
        assert_eq!(
            cursor_column(&input_with_cursor(value, cursor)),
            expected_column
        );
    }

    proptest! {
        #[test]
        fn cursor_column_never_panics(value in ".*", cursor in 0_usize..64) {
            let _ = cursor_column(&input_with_cursor(&value, cursor));
        }
    }

    #[rstest]
    #[case::long_ascii(
        "/very/long/path/that/exceeds/thirty/characters/swapfile",
        30,
        "..s/thirty/characters/swapfile"
    )]
    #[case::non_ascii(
        "/home/rénata/swap/fichier-échange-très-long-nom",
        30,
        "..ichier-échange-très-long-nom"
    )]
    #[case::short_is_kept("/swapfile", 30, "/swapfile")]
    #[case::exact_fit_is_kept("/swap", 5, "/swap")]
    #[case::no_room_for_the_marker("/swapfile", 2, "le")]
    #[case::zero_width("/swapfile", 0, "")]
    fn truncate_tail_keeps_the_end_of_the_path(
        #[case] path: &str,
        #[case] max_chars: usize,
        #[case] expected: &str,
    ) {
        assert_eq!(truncate_tail(path, max_chars), expected);
    }

    #[rstest]
    #[case::running(CreationOutcome::Running, "  Creating the swap file...")]
    #[case::failed(CreationOutcome::Failed, "  Esc return to form")]
    #[case::succeeded(CreationOutcome::Succeeded, "  Esc close")]
    fn progress_footer_offers_esc_only_once_the_creation_ended(
        #[case] outcome: CreationOutcome,
        #[case] expected: &str,
    ) {
        assert_eq!(progress_footer(outcome), expected);
    }

    proptest! {
        #[test]
        fn truncate_tail_never_exceeds_max_chars(path in ".*", max_chars in 0_usize..40) {
            prop_assert!(truncate_tail(&path, max_chars).chars().count() <= max_chars);
        }
    }
}
