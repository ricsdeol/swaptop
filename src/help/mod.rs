//! The keyboard shortcuts as data, and the text of the help overlay built from them.
//!
//! `KEY_BINDINGS` is the single source for the help overlay and for the footer test. The
//! probe test in `probe_tests.rs` presses every key in every scope and fails when
//! `resolve_key` accepts one that has no entry here, so a new shortcut cannot go undocumented.

mod glossary;
#[cfg(test)]
mod probe_tests;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::Tab;

/// Where a key is read: everywhere on a screen, on one tab, or inside one overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Global,
    Overview,
    Processes,
    Filter,
    ProcessDetail,
    Devices,
    Tuning,
    TuningEdit,
    DeviceConfirm,
    DeviceDelete,
    NewSwap,
    Help,
    Explain,
}

/// The keys an entry stands for.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "only the probe test matches keys; the help shows the label"
    )
)]
pub enum Keys {
    Listed(&'static [KeyEvent]),
    /// Every printable character: the scope is a text field.
    AnyPrintable,
}

#[derive(Debug, Clone, Copy)]
pub struct Binding {
    pub scope: Scope,
    #[cfg_attr(not(test), expect(dead_code, reason = "read by the probe test"))]
    pub keys: Keys,
    /// What the help shows in the key column.
    pub label: &'static str,
    pub description: &'static str,
}

impl Binding {
    const fn listed(
        scope: Scope,
        keys: &'static [KeyEvent],
        label: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            scope,
            keys: Keys::Listed(keys),
            label,
            description,
        }
    }

    const fn typing(scope: Scope, label: &'static str, description: &'static str) -> Self {
        Self {
            scope,
            keys: Keys::AnyPrintable,
            label,
            description,
        }
    }

    #[cfg(test)]
    pub fn covers(&self, key: KeyEvent) -> bool {
        match self.keys {
            Keys::Listed(listed) => listed
                .iter()
                .any(|each| each.code == key.code && each.modifiers == key.modifiers),
            Keys::AnyPrintable => {
                matches!(key.code, KeyCode::Char(_))
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
            }
        }
    }
}

const fn plain(character: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
}

const fn special(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

const ENTER: KeyEvent = special(KeyCode::Enter);
const ESC: KeyEvent = special(KeyCode::Esc);
const TAB: KeyEvent = special(KeyCode::Tab);
const BACK_TAB: KeyEvent = special(KeyCode::BackTab);
const BACKSPACE: KeyEvent = special(KeyCode::Backspace);
const UP: KeyEvent = special(KeyCode::Up);
const DOWN: KeyEvent = special(KeyCode::Down);
const LEFT: KeyEvent = special(KeyCode::Left);
const RIGHT: KeyEvent = special(KeyCode::Right);
const PAGE_UP: KeyEvent = special(KeyCode::PageUp);
const PAGE_DOWN: KeyEvent = special(KeyCode::PageDown);
const SPACE: KeyEvent = plain(' ');
const CTRL_C: KeyEvent = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

const MOVE: &[KeyEvent] = &[plain('j'), plain('k'), UP, DOWN];

/// One entry per line. A shortcut added to `input.rs` needs its line here, or the probe test
/// in `probe_tests.rs` fails and names the key and the scope.
#[rustfmt::skip]
pub const KEY_BINDINGS: &[Binding] = &[
    Binding::listed(Scope::Global, &[plain('q'), plain('Q'), CTRL_C], "q/Q  Ctrl+C", "quit"),
    Binding::listed(Scope::Global, &[TAB, BACK_TAB], "Tab  Shift+Tab", "next / previous tab"),
    Binding::listed(Scope::Global, &[plain('1'), plain('2'), plain('3'), plain('4')], "1  2  3  4", "go to a tab"),
    Binding::listed(Scope::Global, &[plain('?')], "?", "this help"),

    Binding::listed(Scope::Overview, MOVE, "j/k  \u{2191}/\u{2193}", "select a panel"),
    Binding::listed(Scope::Overview, &[plain('i')], "i", "explain the selected panel"),

    Binding::listed(Scope::Processes, MOVE, "j/k  \u{2191}/\u{2193}", "move the selection"),
    Binding::listed(Scope::Processes, &[plain('s')], "s", "sort by the next column"),
    Binding::listed(Scope::Processes, &[plain('g')], "g", "group by app, user or cgroup"),
    Binding::listed(Scope::Processes, &[plain('/')], "/", "filter by name or path"),
    Binding::listed(Scope::Processes, &[LEFT, RIGHT], "\u{2190}/\u{2192}", "fold / unfold a group"),
    Binding::listed(Scope::Processes, &[ENTER], "Enter", "process detail, or fold a group"),
    Binding::listed(Scope::Processes, &[plain('i')], "i", "explain the selected process"),

    Binding::typing(Scope::Filter, "any character", "add to the filter"),
    Binding::listed(Scope::Filter, &[BACKSPACE], "Backspace", "delete a character"),
    Binding::listed(Scope::Filter, &[ENTER, ESC], "Enter  Esc", "leave the filter, keep it applied"),

    Binding::listed(Scope::ProcessDetail, &[plain('k')], "k", "kill the process (asks first)"),
    Binding::listed(Scope::ProcessDetail, &[plain('y'), plain('n')], "y  n", "confirm / cancel the kill"),
    Binding::listed(Scope::ProcessDetail, &[ESC, plain('q')], "Esc  q", "back to the table"),

    Binding::listed(Scope::Devices, MOVE, "j/k  \u{2191}/\u{2193}", "move the selection"),
    Binding::listed(Scope::Devices, &[plain('a')], "a", "activate (swapon), needs root"),
    Binding::listed(Scope::Devices, &[plain('d')], "d", "deactivate (swapoff), needs root"),
    Binding::listed(Scope::Devices, &[plain('r')], "r", "reset: off and on again, needs root"),
    Binding::listed(Scope::Devices, &[plain('b')], "b", "add to or remove from /etc/fstab, needs root"),
    Binding::listed(Scope::Devices, &[plain('n')], "n", "new swap file, needs root"),
    Binding::listed(Scope::Devices, &[plain('i')], "i", "explain the selected device"),

    Binding::listed(Scope::Tuning, MOVE, "j/k  \u{2191}/\u{2193}", "move the selection; k on the first row: swap setup"),
    Binding::listed(Scope::Tuning, &[ENTER], "Enter", "change the value, needs root"),
    Binding::listed(Scope::Tuning, &[plain('s')], "s", "save it for boot, needs root"),
    Binding::listed(Scope::Tuning, &[plain('u')], "u", "undo this session's changes, needs root"),
    Binding::listed(Scope::Tuning, &[plain('i')], "i", "explain the setting or the swap setup"),

    Binding::listed(Scope::TuningEdit, &[plain('0'), plain('1'), plain('2'), plain('3'), plain('4'), plain('5'), plain('6'), plain('7'), plain('8'), plain('9'), plain('-')], "0-9  -", "type the new value"),
    Binding::listed(Scope::TuningEdit, &[BACKSPACE], "Backspace", "delete a character"),
    Binding::listed(Scope::TuningEdit, &[ENTER], "Enter", "apply it now"),
    Binding::listed(Scope::TuningEdit, &[ESC], "Esc", "cancel"),

    Binding::listed(Scope::DeviceConfirm, &[plain('c'), ENTER], "c  Enter", "confirm"),
    Binding::listed(Scope::DeviceConfirm, &[ESC], "Esc", "cancel"),

    Binding::listed(Scope::DeviceDelete, &[plain('c'), ENTER], "c  Enter", "confirm"),
    Binding::listed(Scope::DeviceDelete, &[SPACE], "Space", "also delete the swap file"),
    Binding::listed(Scope::DeviceDelete, &[plain('f')], "f", "drop its fstab line too (after Space)"),
    Binding::listed(Scope::DeviceDelete, &[ESC], "Esc", "cancel"),

    Binding::listed(Scope::NewSwap, &[TAB], "Tab", "complete the path"),
    Binding::listed(Scope::NewSwap, &[UP, DOWN], "\u{2191}/\u{2193}", "next / previous field"),
    Binding::listed(Scope::NewSwap, &[plain('j'), plain('k')], "j/k", "the same, on toggles and buttons"),
    Binding::listed(Scope::NewSwap, &[SPACE], "Space", "toggle the unit, activation or boot entry"),
    Binding::listed(Scope::NewSwap, &[ENTER], "Enter", "create, or pick a completion"),
    Binding::listed(Scope::NewSwap, &[plain('c')], "c", "activate a swap file that exists"),
    Binding::listed(Scope::NewSwap, &[ESC], "Esc", "close, or back to the form"),

    Binding::listed(Scope::Help, MOVE, "j/k  \u{2191}/\u{2193}", "scroll"),
    Binding::listed(Scope::Help, &[PAGE_UP, PAGE_DOWN], "PgUp  PgDn", "scroll a page"),
    Binding::listed(Scope::Help, &[ESC, plain('?'), plain('q')], "Esc  ?  q", "close"),

    Binding::listed(Scope::Explain, MOVE, "j/k  \u{2191}/\u{2193}", "scroll"),
    Binding::listed(Scope::Explain, &[PAGE_UP, PAGE_DOWN], "PgUp  PgDn", "scroll a page"),
    Binding::listed(Scope::Explain, &[ESC, plain('i'), plain('q')], "Esc  i  q", "close"),
];

pub fn bindings(scope: Scope) -> impl Iterator<Item = &'static Binding> {
    KEY_BINDINGS
        .iter()
        .filter(move |binding| binding.scope == scope)
}

/// Columns of text in the help overlay, without borders and padding.
pub const CONTENT_WIDTH: usize = 72;
/// Columns the key label and the glossary term take before the text.
pub const KEY_COLUMN: usize = 18;
pub const TERM_COLUMN: usize = 14;
/// Rows `PgUp` and `PgDn` scroll the help by.
pub const PAGE_ROWS: i16 = 10;

/// A row of the help overlay. Text is wrapped to `CONTENT_WIDTH` here, not when drawing, so
/// the reducer knows exactly how many rows there are to scroll through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpLine {
    Heading(&'static str),
    Blank,
    Key {
        label: &'static str,
        description: &'static str,
    },
    /// The first row of a definition carries the term; the rest of its rows do not.
    Definition {
        term: Option<&'static str>,
        text: String,
    },
    /// A row of a paragraph that spans the whole width.
    Text(String),
}

/// Closes the help of every tab: the same numbers are there for an agent, without the UI.
const AGENTS_HEADING: &str = "AI agents and scripts";
const AGENTS_TEXT: &str = "An AI agent such as Claude Code, Codex or Gemini CLI can help \
    diagnose memory and swap with the numbers shown here. Ask it to run `swaptop report`: \
    without a terminal and without root, it prints these figures, the verdict, the devices, \
    the processes and the kernel settings as JSON Lines, then exits. `swaptop report \
    --interval 5 --duration 60` samples a minute. `swaptop --help` explains every field, so \
    tell the agent to read it first. The report only reads: changes stay here, where you \
    confirm each one.";

/// The scopes the help of a tab lists, each under its own heading.
fn sections(tab: Tab) -> &'static [(&'static str, Scope)] {
    match tab {
        Tab::Overview => &[("Overview", Scope::Overview), ("Everywhere", Scope::Global)],
        Tab::Processes => &[
            ("Processes", Scope::Processes),
            ("Filter (after /)", Scope::Filter),
            ("Process detail (Enter)", Scope::ProcessDetail),
            ("Everywhere", Scope::Global),
        ],
        Tab::Tuning => &[
            ("Tuning", Scope::Tuning),
            ("Editing a value (Enter)", Scope::TuningEdit),
            ("Everywhere", Scope::Global),
        ],
        Tab::Devices => &[
            ("Devices", Scope::Devices),
            ("Confirmation", Scope::DeviceConfirm),
            ("Deactivating a swap file (d)", Scope::DeviceDelete),
            ("New swap file (n)", Scope::NewSwap),
            ("Everywhere", Scope::Global),
        ],
    }
}

pub fn title(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "Overview",
        Tab::Processes => "Processes",
        Tab::Devices => "Devices",
        Tab::Tuning => "Tuning",
    }
}

pub fn lines(tab: Tab) -> Vec<HelpLine> {
    let mut lines = Vec::new();
    for (heading, scope) in sections(tab) {
        lines.push(HelpLine::Heading(heading));
        lines.extend(bindings(*scope).map(|binding| HelpLine::Key {
            label: binding.label,
            description: binding.description,
        }));
        lines.push(HelpLine::Blank);
    }
    lines.push(HelpLine::Heading("Glossary"));
    for (term, definition) in glossary::entries(tab) {
        let mut rows = wrap(definition, CONTENT_WIDTH - TERM_COLUMN);
        let first = rows.remove(0);
        lines.push(HelpLine::Definition {
            term: Some(term),
            text: first,
        });
        lines.extend(
            rows.into_iter()
                .map(|text| HelpLine::Definition { term: None, text }),
        );
    }
    lines.push(HelpLine::Blank);
    lines.push(HelpLine::Heading(AGENTS_HEADING));
    lines.extend(
        wrap(AGENTS_TEXT, CONTENT_WIDTH)
            .into_iter()
            .map(HelpLine::Text),
    );
    lines
}

pub fn line_count(tab: Tab) -> usize {
    lines(tab).len()
}

/// Greedy word wrap on character count; a word longer than `width` is cut into rows of
/// `width`, so a long path is never lost off the edge. Always returns at least one row.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    for mut word in text.split_whitespace() {
        while width > 0 && word.chars().count() > width {
            let split = word
                .char_indices()
                .nth(width)
                .map_or(word.len(), |(offset, _)| offset);
            if !row.is_empty() {
                rows.push(std::mem::take(&mut row));
            }
            rows.push(word[..split].to_string());
            word = &word[split..];
        }
        let needed = row.chars().count() + usize::from(!row.is_empty()) + word.chars().count();
        if !row.is_empty() && needed > width {
            rows.push(std::mem::take(&mut row));
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(word);
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const ALL_TABS: [Tab; 4] = [Tab::Overview, Tab::Processes, Tab::Devices, Tab::Tuning];

    #[rstest]
    #[case::fits("one two", 10, &["one two"])]
    #[case::breaks_between_words("one two three", 7, &["one two", "three"])]
    #[case::exact_fit("abc def", 7, &["abc def"])]
    #[case::long_word_is_cut("a bigword b", 3, &["a", "big", "wor", "d b"])]
    #[case::empty("", 5, &[""])]
    fn wrap_breaks_on_word_boundaries(
        #[case] text: &str,
        #[case] width: usize,
        #[case] expected: &[&str],
    ) {
        assert_eq!(wrap(text, width), expected);
    }

    #[test]
    fn every_tab_help_ends_by_pointing_agents_to_swaptop_report() {
        for tab in ALL_TABS {
            let rows = lines(tab);
            let heading = rows
                .iter()
                .rposition(|row| matches!(row, HelpLine::Heading(AGENTS_HEADING)))
                .expect("agents section");
            let text: Vec<&str> = rows[heading + 1..]
                .iter()
                .map(|row| match row {
                    HelpLine::Text(text) => text.as_str(),
                    other => panic!("{tab:?}: unexpected row {other:?} after the agents heading"),
                })
                .collect();
            let paragraph = text.join(" ");
            for expected in ["`swaptop report`", "`swaptop --help`", "JSON Lines"] {
                assert!(paragraph.contains(expected), "{tab:?} misses {expected}");
            }
        }
    }

    #[test]
    fn every_row_of_the_help_fits_its_columns() {
        for tab in ALL_TABS {
            for line in lines(tab) {
                match line {
                    HelpLine::Heading(text) => assert!(text.chars().count() <= CONTENT_WIDTH),
                    HelpLine::Blank => {}
                    HelpLine::Key { label, description } => {
                        assert!(
                            label.chars().count() < KEY_COLUMN,
                            "{label:?} is too wide for the key column"
                        );
                        assert!(
                            KEY_COLUMN + description.chars().count() <= CONTENT_WIDTH,
                            "{description:?} does not fit next to its key"
                        );
                    }
                    HelpLine::Definition { term, text } => {
                        assert!(term.is_none_or(|term| term.chars().count() < TERM_COLUMN));
                        assert!(
                            TERM_COLUMN + text.chars().count() <= CONTENT_WIDTH,
                            "{text:?}"
                        );
                    }
                    HelpLine::Text(text) => {
                        assert!(text.chars().count() <= CONTENT_WIDTH, "{text:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_tab_lists_its_keys_before_the_glossary() {
        for tab in ALL_TABS {
            let rows = lines(tab);
            let glossary_start = rows
                .iter()
                .position(|row| matches!(row, HelpLine::Heading("Glossary")))
                .expect("glossary heading");
            assert!(
                rows[..glossary_start]
                    .iter()
                    .any(|row| matches!(row, HelpLine::Key { .. }))
            );
            assert!(
                rows[glossary_start..]
                    .iter()
                    .any(|row| matches!(row, HelpLine::Definition { .. }))
            );
        }
    }

    #[test]
    fn a_tab_help_lists_the_global_keys_and_its_own() {
        let rows = lines(Tab::Devices);
        let has_key = |wanted: &str| {
            rows.iter()
                .any(|row| matches!(row, HelpLine::Key { label, .. } if *label == wanted))
        };
        assert!(has_key("a") && has_key("?"));
        assert!(!has_key("g"), "grouping belongs to the Processes tab");
    }
}
