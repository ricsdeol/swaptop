//! `swaptop report`: the read-only, non-interactive mode for agents and scripts. It drives the
//! same reducer as the TUI through the same bridge and prints JSON Lines instead of drawing.

mod clock;
mod lines;
mod summary;

use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::time::{Duration, Instant, SystemTime};

use crate::actions::Action;
use crate::app::{AppState, Tab};
use crate::commands::PlatformCommand;

pub use lines::{ReportLine, SCHEMA_VERSION};
use summary::SummaryBuilder;

pub const INTERVAL_RANGE: RangeInclusive<u32> = 1..=60;
/// Starts at the warm-up, so a window always covers it.
pub const DURATION_RANGE: RangeInclusive<u32> = 5..=3600;
pub const TOP_RANGE: RangeInclusive<u32> = 0..=100;
pub const DEFAULT_TOP: u32 = 10;

/// How long after the start the first sample waits. Rates need two collections and the
/// verdict reads `measuring` until they span a whole second; five seconds also give the 10s
/// average and the per-process swap growth a few points instead of one.
pub const WARM_UP: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportOptions {
    pub interval_seconds: u32,
    /// `None` takes a single sample.
    pub duration_seconds: Option<u32>,
    /// How many processes each sample lists, biggest swap first.
    pub top: u32,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            interval_seconds: 1,
            duration_seconds: None,
            top: DEFAULT_TOP,
        }
    }
}

impl ReportOptions {
    /// One sample every interval for the whole duration, rounded down, and at least one.
    pub fn sample_count(&self) -> u32 {
        self.duration_seconds
            .map_or(1, |duration| (duration / self.interval_seconds).max(1))
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_seconds))
    }
}

/// What the report loop does after an action: the command to forward to the bridge, the lines
/// to print, and whether every sample has been printed.
#[derive(Debug, Default)]
pub struct Step {
    pub command: Option<PlatformCommand>,
    pub lines: Vec<ReportLine>,
    pub finished: bool,
}

/// The report's decisions, kept apart from the async loop in `main` so they can be tested:
/// when a sample is due, what each line holds, and the summary.
pub struct ReportSession {
    state: AppState,
    options: ReportOptions,
    kernel_release: Option<String>,
    started: Instant,
    started_at: SystemTime,
    meta_written: bool,
    /// Whether the collection in flight delivered a snapshot; a failed one leaves the state of
    /// the one before, which must not be printed again as a new sample.
    collection_delivered: bool,
    next_sample_due: Instant,
    samples_written: u32,
    summary: SummaryBuilder,
}

impl ReportSession {
    pub fn new(
        state: AppState,
        options: ReportOptions,
        kernel_release: Option<String>,
        started: Instant,
        started_at: SystemTime,
    ) -> Self {
        Self {
            state,
            options,
            kernel_release,
            started,
            started_at,
            meta_written: false,
            collection_delivered: false,
            next_sample_due: started + WARM_UP,
            samples_written: 0,
            summary: SummaryBuilder::default(),
        }
    }

    /// Asks for the tuning settings, which the meta line reports, then stays on the Processes
    /// tab so every collection reads the processes.
    pub fn start(&mut self) -> Option<PlatformCommand> {
        let load_tuning = self.state.handle_action(Action::SelectTab(Tab::Tuning));
        self.state.handle_action(Action::SelectTab(Tab::Processes));
        load_tuning
    }

    /// A collection every second, whatever the interval, so the rates, the 10s average and
    /// the summary peaks match what the TUI sees.
    pub fn tick(&mut self) -> Option<PlatformCommand> {
        self.state.handle_action(Action::Tick)
    }

    pub fn handle(&mut self, action: Action, now: Instant) -> Step {
        let mut lines = Vec::new();
        let elapsed = self.elapsed(now);
        if let Action::SetError(message) = &action {
            self.push_meta(&mut lines);
            lines.push(lines::error_line(message, elapsed));
        }
        let loads_tuning = matches!(action, Action::TuningLoaded(_));
        let applies_snapshot = matches!(action, Action::UpdateSnapshot(_));
        let finishes_collect = matches!(action, Action::CollectFinished);

        let command = self.state.handle_action(action);

        if applies_snapshot {
            self.collection_delivered = true;
            self.summary.observe(&self.state, elapsed);
        }
        let ready = self.state.current.is_some() && self.state.tuning.snapshot().is_some();
        if (loads_tuning || applies_snapshot) && ready {
            self.push_meta(&mut lines);
        }
        let delivered = finishes_collect && std::mem::take(&mut self.collection_delivered);
        if delivered && self.sample_is_due(now) {
            self.push_meta(&mut lines);
            lines.push(lines::sample_line(
                &self.state,
                self.samples_written,
                elapsed,
                self.options.top,
            ));
            self.samples_written += 1;
            self.schedule_next_sample(now);
        }
        Step {
            command,
            lines,
            finished: self.is_finished(),
        }
    }

    /// The closing lines: the meta line if nothing was printed yet, then the summary.
    pub fn finish(&mut self, now: Instant) -> Vec<ReportLine> {
        let mut lines = Vec::new();
        self.push_meta(&mut lines);
        lines.push(self.summary.line(
            self.samples_written,
            self.elapsed(now),
            !self.is_finished(),
            self.options.top,
        ));
        lines
    }

    /// The next slot of the interval grid after `now`: slots missed by failed collections are
    /// skipped, never caught up with samples back to back.
    fn schedule_next_sample(&mut self, now: Instant) {
        while self.next_sample_due <= now {
            self.next_sample_due += self.options.interval();
        }
    }

    fn sample_is_due(&self, now: Instant) -> bool {
        !self.is_finished() && now >= self.next_sample_due
    }

    fn is_finished(&self) -> bool {
        self.samples_written >= self.options.sample_count()
    }

    fn elapsed(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.started).as_secs_f64()
    }

    fn push_meta(&mut self, lines: &mut Vec<ReportLine>) {
        if self.meta_written {
            return;
        }
        self.meta_written = true;
        lines.push(lines::meta_line(
            &self.state,
            &self.options,
            self.kernel_release.clone(),
            clock::rfc3339_utc(self.started_at),
        ));
    }
}

/// Whether the reader is still there after a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Open,
    /// The reader went away (`swaptop report | head -1`): stop quietly, it is not an error.
    Closed,
}

/// Writes each line as one JSON object and flushes, so a reader sees every line at once.
pub fn write_lines(writer: &mut impl Write, lines: &[ReportLine]) -> io::Result<Output> {
    let written = lines.iter().try_for_each(|line| {
        serde_json::to_writer(&mut *writer, line)?;
        writer.write_all(b"\n")
    });
    match written.and_then(|()| writer.flush()) {
        Ok(()) => Ok(Output::Open),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(Output::Closed),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
