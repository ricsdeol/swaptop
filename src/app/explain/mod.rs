//! What the `i` popover says about the selected element, in the order a reader needs it: a
//! two-line summary with a verdict on top, then the detail below: what the thing is, how its
//! numbers add up, whether the current values are a problem, the terms that confuse, what
//! can be done and where each number comes from. Pure: it reads the state and reuses the
//! thresholds of the verdict, it keeps no copy of them.

mod device;
mod overview;
mod process;
mod tuning;

use crate::app::verdict::PressureLevel;
use crate::app::{AppState, ExplainTarget, OverviewPanel};
use crate::help::wrap;

/// A swap rate below this, in either direction, counts as steady.
pub const NOTICEABLE_RATE_BYTES_PER_SEC: f64 = 1.0;

/// Columns of text in the popover; the text is wrapped to this width here, not when drawing,
/// so the reducer knows how many rows there are to scroll through.
pub const TEXT_WIDTH: usize = 64;

pub(super) const WHAT_IT_IS: &str = "What it is";
pub(super) const HOW_IT_ADDS_UP: &str = "How the numbers fit together";
pub(super) const RIGHT_NOW: &str = "Is it a problem now?";
pub(super) const CONFUSING_TERMS: &str = "Terms that confuse";
pub(super) const WHAT_TO_DO: &str = "What you can do";
pub(super) const SOURCES: &str = "Where the numbers come from";

const WAITING: &str = "Waiting for the first reading.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub level: PressureLevel,
    pub text: String,
}

impl Assessment {
    pub(super) fn new(level: PressureLevel, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }

    pub(super) fn ok(text: impl Into<String>) -> Self {
        Self::new(PressureLevel::Ok, text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub heading: &'static str,
    pub paragraphs: Vec<String>,
}

impl Section {
    pub(super) fn new(heading: &'static str, paragraphs: Vec<String>) -> Self {
        Self {
            heading,
            paragraphs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub title: String,
    pub summary: Vec<String>,
    pub assessment: Assessment,
    pub sections: Vec<Section>,
}

/// A row of the popover, already wrapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplainRow {
    Text(String),
    /// Where a number comes from: reference material, drawn dimmer.
    Source(String),
    Heading(&'static str),
    Blank,
    /// The first row of the verdict carries its symbol; the rest only indent.
    Verdict {
        level: PressureLevel,
        lead: bool,
        text: String,
    },
}

/// The symbol and its space take this many columns on the verdict rows.
const VERDICT_INDENT: usize = 2;

impl Explanation {
    pub fn rows(&self, width: usize) -> Vec<ExplainRow> {
        let mut rows: Vec<ExplainRow> = self
            .summary
            .iter()
            .flat_map(|paragraph| wrap(paragraph, width))
            .map(ExplainRow::Text)
            .collect();
        rows.push(ExplainRow::Blank);
        for (position, text) in wrap(&self.assessment.text, width - VERDICT_INDENT)
            .into_iter()
            .enumerate()
        {
            rows.push(ExplainRow::Verdict {
                level: self.assessment.level,
                lead: position == 0,
                text,
            });
        }
        for section in self
            .sections
            .iter()
            .filter(|section| !section.paragraphs.is_empty())
        {
            rows.push(ExplainRow::Blank);
            rows.push(ExplainRow::Heading(section.heading));
            for paragraph in &section.paragraphs {
                for text in wrap(paragraph, width) {
                    rows.push(if section.heading == SOURCES {
                        ExplainRow::Source(text)
                    } else {
                        ExplainRow::Text(text)
                    });
                }
            }
        }
        rows
    }
}

pub fn explain(state: &AppState, target: &ExplainTarget) -> Explanation {
    match target {
        ExplainTarget::Process { pid } => process::explain_process(state, *pid),
        ExplainTarget::Device { path } => state
            .devices
            .iter()
            .find(|device| &device.path == path)
            .map_or_else(
                || {
                    gone(
                        path.display().to_string(),
                        "device",
                        "the list of swap devices",
                    )
                },
                |device| device::explain_device(state, device),
            ),
        ExplainTarget::Panel(panel) => match panel {
            OverviewPanel::Ram => overview::explain_ram(state),
            OverviewPanel::Swap => overview::explain_swap(state),
            OverviewPanel::Verdict => overview::explain_verdict(state),
            OverviewPanel::Pressure => overview::explain_pressure(state),
            OverviewPanel::Activity => overview::explain_activity(state),
        },
        ExplainTarget::Tunable(id) => tuning::explain_tunable(state, *id),
    }
}

/// How many rows the popover of `target` has, for the scroll limit.
pub fn row_count(state: &AppState, target: &ExplainTarget) -> usize {
    explain(state, target).rows(TEXT_WIDTH).len()
}

fn gone(title: String, noun: &str, listing: &str) -> Explanation {
    Explanation {
        title,
        summary: vec![format!("This {noun} is no longer in {listing}.")],
        assessment: Assessment::ok("Nothing to worry about."),
        sections: vec![],
    }
}

fn waiting(title: &str) -> Explanation {
    Explanation {
        title: title.to_string(),
        summary: vec![],
        assessment: Assessment::ok(WAITING),
        sections: vec![],
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the formatted size has three significant digits, far fewer than f64 holds"
    )]
    human_bytes::human_bytes(bytes as f64)
}

/// A swap rate with its sign, as the Swap delta column shows it.
pub(super) fn format_signed_rate(rate: f64) -> String {
    if rate.abs() < NOTICEABLE_RATE_BYTES_PER_SEC {
        return "0 B/s".to_string();
    }
    let sign = if rate > 0.0 { '+' } else { '-' };
    format!("{sign}{}/s", human_bytes::human_bytes(rate.abs()))
}

/// `part` as a whole percentage of `whole`; zero when there is no whole.
pub(super) fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    u64::try_from(u128::from(part) * 100 / u128::from(whole)).unwrap_or(100)
}

#[cfg(test)]
mod tests;
