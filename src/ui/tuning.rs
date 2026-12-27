use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, HighlightSpacing, Padding, Paragraph, Row, Table, TableState, Wrap,
    },
};

use crate::app::{Advice, AppState, Overlay, advise, classify_swap_setup};
use crate::help::wrap;
use crate::platform::tuning::{Tunable, TunableReading, TunableSource};
use crate::platform::{SwapKind, TunableId};
use crate::ui::design;
use crate::ui::statusbar::Hint;

const SWAPTOP_CONF: &str = "/etc/sysctl.d/90-swaptop.conf";
const MISSING: &str = "-";
/// The table border, the header row and one row per setting.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a handful of settings fit in u16"
)]
const TABLE_HEIGHT: u16 = TunableId::ALL.len() as u16 + 3;
/// The table gives rows back, down to this, so the explanation keeps its room: two borders,
/// five lines of text and the action line.
const MIN_TABLE_HEIGHT: u16 = 5;
const DETAIL_MIN_HEIGHT: u16 = 8;
/// The boot-value warning is a sixth line of text.
const BOOT_WARNING_HEIGHT: u16 = 1;
/// The suggested value is one more line of text.
const SUGGESTION_HEIGHT: u16 = 1;
/// The borders of the swap setup block.
const SETUP_BORDERS: u16 = 2;
const SETTING_WIDTH: u16 = 26;
const VALUE_WIDTH: u16 = 9;
const COLUMN_SPACING: u16 = 2;
/// Borders, the selection marker, three fixed columns and the spacing between the four columns.
const FIXED_WIDTH: u16 = 2 + 2 + SETTING_WIDTH + 2 * VALUE_WIDTH + 3 * COLUMN_SPACING;

pub fn hints(state: &AppState) -> &'static [Hint] {
    if matches!(state.overlay, Overlay::TuningEdit(_)) {
        &[("Enter", "apply"), ("Esc", "cancel")]
    } else if state.tuning.setup_focused() {
        &[("j", "table"), ("i", "explain")]
    } else {
        &[
            ("j/k", "navigate"),
            ("Enter", "change"),
            ("s", "save on boot"),
        ]
    }
}

/// The setup is on screen whenever the table is: in its own block or in the table title.
pub fn shows_setup(height: u16, state: &AppState) -> bool {
    state.current.is_some() && height > 0
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let advices = advise(state);
    let id = state.tuning.selected_id();
    let suggestion = suggested(&advices, id);
    let warned_height = warned_detail_height(state, id);
    let table_height = area
        .height
        .saturating_sub(warned_height)
        .clamp(MIN_TABLE_HEIGHT, TABLE_HEIGHT);

    // The block only takes rows that neither the table nor any row's explanation needs, so
    // moving the selection does not move the table.
    let largest_detail_height = TunableId::ALL
        .into_iter()
        .map(|id| {
            let suggestion_height = suggested(&advices, id).map_or(0, |_| SUGGESTION_HEIGHT);
            warned_detail_height(state, id) + suggestion_height
        })
        .max()
        .unwrap_or(DETAIL_MIN_HEIGHT);
    let room = area
        .height
        .saturating_sub(TABLE_HEIGHT + largest_detail_height + SETUP_BORDERS);
    // Before the first snapshot there is no setup to show.
    let known = state.current.is_some();
    let setup_height = match u16::try_from(advices.len().max(1))
        .unwrap_or(u16::MAX)
        .min(room)
    {
        lines if known && lines > 0 => lines + SETUP_BORDERS,
        _ => 0,
    };
    let layout = Layout::vertical([
        Constraint::Length(setup_height),
        Constraint::Length(table_height),
        Constraint::Min(0),
    ])
    .split(area);
    if setup_height > 0 {
        render_setup(frame, layout[0], state, &advices);
    }
    let title_advices = (known && setup_height == 0).then_some(advices.as_slice());
    render_table(frame, layout[1], state, &advices, title_advices);
    render_detail(frame, layout[2], state, suggestion);
}

/// The explanation of a row, with the boot warning it may carry.
fn warned_detail_height(state: &AppState, id: TunableId) -> u16 {
    if boot_value_differs(id.tunable(), reading(state, id)) {
        DETAIL_MIN_HEIGHT + BOOT_WARNING_HEIGHT
    } else {
        DETAIL_MIN_HEIGHT
    }
}

/// The advice that would change `id`, among the ones of this frame.
fn suggested(advices: &[Advice], id: TunableId) -> Option<&Advice> {
    advices
        .iter()
        .find(|advice| advice.suggestion.is_some_and(|change| change.id == id))
}

/// The table title, which carries the setup when its block does not fit.
fn table_title(state: &AppState, advices: Option<&[Advice]>) -> String {
    let Some(advices) = advices else {
        return " Kernel memory settings ".to_string();
    };
    let setup = classify_swap_setup(&state.devices, state.zswap.as_ref());
    let changes = match advices.len() {
        0 => "no change".to_string(),
        1 => "1 suggestion".to_string(),
        count => format!("{count} suggestions"),
    };
    format!(
        " Kernel memory settings · swap: {}, {changes} ",
        setup.label()
    )
}

fn render_setup(frame: &mut Frame, area: Rect, state: &AppState, advices: &[Advice]) {
    let setup = classify_swap_setup(&state.devices, state.zswap.as_ref());
    let (border_style, title_style) = if state.tuning.setup_focused() {
        (design::border_focus(), design::accent())
    } else {
        (design::dim(), design::strong())
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            format!(" Swap setup: {} ", setup.label()),
            title_style,
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<Line> = setup_lines(advices, inner.width.into(), inner.height.into())
        .into_iter()
        .map(|text| Line::styled(text, design::body()))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// One line per advice in `room` rows; what does not fit is counted, not dropped silently.
fn setup_lines(advices: &[Advice], width: usize, room: usize) -> Vec<String> {
    if advices.is_empty() {
        return vec!["No change suggested.".to_string()];
    }
    let line = |advice: &Advice, width: usize| {
        fit_head(&format!("{}: {}", advice.headline, advice.evidence), width)
    };
    if advices.len() <= room {
        return advices.iter().map(|advice| line(advice, width)).collect();
    }
    if room <= 1 {
        let more = format!(" (+{} more)", advices.len() - 1);
        let head = line(&advices[0], width.saturating_sub(more.len()));
        return vec![format!("{head}{more}")];
    }
    let mut lines: Vec<String> = advices[..room - 1]
        .iter()
        .map(|advice| line(advice, width))
        .collect();
    lines.push(format!("+{} more: i explains", advices.len() - (room - 1)));
    lines
}

/// Cuts the end of a text that does not fit.
fn fit_head(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let head: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{head}…")
}

fn reading(state: &AppState, id: TunableId) -> Option<&TunableReading> {
    state.tuning.snapshot()?.reading(id)
}

fn render_table(
    frame: &mut Frame,
    area: Rect,
    state: &AppState,
    advices: &[Advice],
    title_advices: Option<&[Advice]>,
) {
    let (border_style, title_style) = if title_advices.is_some() && state.tuning.setup_focused() {
        (design::border_focus(), design::accent())
    } else {
        (design::dim(), design::strong())
    };
    let header = Row::new(["Setting", "Current", "Default", "Persisted"].map(|title| {
        let cell = Cell::from(title).style(design::column_header());
        if title == "Setting" || title == "Persisted" {
            cell
        } else {
            Cell::from(Line::from(title).right_aligned()).style(design::column_header())
        }
    }));

    let persisted_width = usize::from(area.width.saturating_sub(FIXED_WIDTH));
    let rows: Vec<Row> = TunableId::ALL
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let tunable = id.tunable();
            let reading = reading(state, id);
            let current = reading.and_then(|reading| reading.current.as_deref());
            let persisted_label = reading
                .and_then(|reading| reading.persisted.as_ref())
                .map_or_else(
                    || MISSING.to_string(),
                    |persisted| fit_tail(&persisted.origin_label(), persisted_width),
                );

            let selected = index == state.tuning.selected && !state.tuning.setup_focused();
            let current_style = match (current, state.tuning.is_changed(id)) {
                (None, _) => design::dim_in_row(selected),
                (Some(_), true) => design::warning_strong(),
                (Some(_), false) => design::strong(),
            };
            let persisted_style = if boot_value_differs(tunable, reading) {
                design::warning()
            } else {
                design::body()
            };

            let current_text = match suggested(advices, id).and_then(|advice| advice.suggestion) {
                Some(change) => format!("{} → {}", current.unwrap_or(MISSING), change.value),
                None => current.unwrap_or(MISSING).to_string(),
            };

            let row = Row::new(vec![
                Cell::from(tunable.name),
                Cell::from(Line::from(current_text).right_aligned()).style(current_style),
                Cell::from(Line::from(tunable.default).right_aligned())
                    .style(design::dim_in_row(selected)),
                Cell::from(persisted_label).style(persisted_style),
            ]);
            if selected {
                row.style(design::selected_row())
            } else {
                row
            }
        })
        .collect();

    let widths = [
        Constraint::Length(SETTING_WIDTH),
        Constraint::Length(VALUE_WIDTH),
        Constraint::Length(VALUE_WIDTH),
        Constraint::Min(10),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(COLUMN_SPACING)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style)
                .title(Span::styled(table_title(state, title_advices), title_style)),
        )
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(design::table_highlight());

    let highlighted = (!state.tuning.setup_focused()).then_some(state.tuning.selected);
    let mut table_state = TableState::default().with_selected(highlighted);
    frame.render_stateful_widget(table, area, &mut table_state);
}

/// Cuts the start of a path that does not fit, so the file name stays readable.
fn fit_tail(text: &str, width: usize) -> String {
    let length = text.chars().count();
    if length <= width {
        return text.to_string();
    }
    let tail: String = text
        .chars()
        .skip(length - width.saturating_sub(1))
        .collect();
    format!("…{tail}")
}

/// A sysctl file that disagrees with the live value will change it at the next boot. The
/// kernel command line spells booleans differently from sysfs, so zswap is left out.
fn boot_value_differs(tunable: &Tunable, reading: Option<&TunableReading>) -> bool {
    let Some(reading) = reading else {
        return false;
    };
    match (&reading.current, &reading.persisted) {
        (Some(current), Some(persisted)) if tunable.source == TunableSource::Sysctl => {
            *current != persisted.value
        }
        _ => false,
    }
}

fn render_detail(frame: &mut Frame, area: Rect, state: &AppState, suggestion: Option<&Advice>) {
    let tunable = state.tuning.selected_tunable();
    let title = tunable.range.map_or_else(
        || format!(" {} (read-only) ", tunable.name),
        |range| format!(" {} ({range}) ", tunable.name),
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(design::dim())
        .padding(Padding::horizontal(1))
        .title(Span::styled(title, design::strong()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let layout = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(inner);
    frame.render_widget(
        Paragraph::new(explanation_lines(state, tunable, suggestion, layout[0]))
            .wrap(Wrap { trim: true }),
        layout[0],
    );
    frame.render_widget(Paragraph::new(action_line(state, tunable)), layout[1]);
}

fn explanation_lines(
    state: &AppState,
    tunable: &Tunable,
    suggestion: Option<&Advice>,
    area: Rect,
) -> Vec<Line<'static>> {
    let has_zram = state
        .devices
        .iter()
        .any(|device| device.active && device.kind == SwapKind::Zram);
    let has_zswap = state.zswap.as_ref().is_some_and(|zswap| zswap.enabled);
    let (summary, note) = tunable.explanation(has_zram, has_zswap);

    let mut lines = vec![Line::styled(summary, design::body())];
    if !note.is_empty() {
        lines.push(Line::styled(note, design::highlight()));
    }
    if let Some(advice) = suggestion
        && let Some(change) = advice.suggestion
    {
        lines.push(Line::styled(
            format!("Suggested {}: {}", change.value, advice.evidence),
            design::warning(),
        ));
    }
    let reading = reading(state, tunable.id);
    if boot_value_differs(tunable, reading)
        && let Some(persisted) = reading.and_then(|reading| reading.persisted.as_ref())
    {
        lines.push(Line::styled(
            format!(
                "At the next boot this becomes {} ({}).",
                persisted.value,
                persisted.origin_label()
            ),
            design::warning(),
        ));
    }
    // The general note gives way to the suggestion, which is about this machine.
    let width = usize::from(area.width);
    let rows: usize = lines
        .iter()
        .map(|line| wrap(&line.to_string(), width).len())
        .sum();
    if suggestion.is_some() && !note.is_empty() && rows > usize::from(area.height) {
        lines.remove(1);
    }
    lines
}

fn action_line(state: &AppState, tunable: &Tunable) -> Line<'static> {
    if let Overlay::TuningEdit(text) = &state.overlay {
        return Line::from(vec![
            Span::styled("Change: ", design::dim()),
            Span::styled(format!("[{text}_]"), design::strong()),
            Span::styled(
                format!("  applies now; s then saves it to {SWAPTOP_CONF}"),
                design::dim(),
            ),
        ]);
    }
    if tunable.range.is_none() {
        return Line::styled(
            format!(
                "Read-only: set {}=<value> on the kernel command line",
                tunable.name
            ),
            design::dim(),
        );
    }
    if !state.is_root {
        return Line::styled(
            "Read-only: run as root (sudo swaptop) to change settings",
            design::dim(),
        );
    }
    match state.tuning.changed_count() {
        0 => Line::default(),
        count => Line::styled(
            format!("{count} changed this session, u restores the old values"),
            design::warning(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[rstest::rstest]
    #[case::fits("/etc/sysctl.conf", 26, "/etc/sysctl.conf")]
    #[case::exact("/etc/sysctl.d/99-zram.conf", 26, "/etc/sysctl.d/99-zram.conf")]
    #[case::keeps_the_file_name(
        "/etc/sysctl.d/99-swappiness.conf",
        26,
        "…sctl.d/99-swappiness.conf"
    )]
    #[case::no_room("/etc/sysctl.conf", 0, "…")]
    fn fit_tail_keeps_the_end_of_a_long_path(
        #[case] text: &str,
        #[case] width: usize,
        #[case] expected: &str,
    ) {
        assert_eq!(fit_tail(text, width), expected);
    }

    #[rstest::rstest]
    #[case::all_fit(3, &["a: one", "b: two", "c: three"])]
    #[case::the_last_line_counts_the_rest(2, &["a: one", "+2 more: i explains"])]
    #[case::one_row(1, &["a: one (+2 more)"])]
    fn setup_lines_count_what_does_not_fit(#[case] room: usize, #[case] expected: &[&str]) {
        let advices =
            [("a", "one"), ("b", "two"), ("c", "three")].map(|(headline, evidence)| Advice {
                rule: crate::app::RuleId::PageClusterWithZram,
                headline: headline.to_string(),
                evidence: evidence.to_string(),
                prescription: String::new(),
                cost: String::new(),
                source: "",
                suggestion: None,
            });
        assert_eq!(setup_lines(&advices, 40, room), expected);
    }
}
