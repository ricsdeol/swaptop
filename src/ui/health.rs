use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, RenderDirection, Sparkline},
};

use crate::app::memory_health::Series;
use crate::app::verdict::{
    PSI_FULL_HIGH_PERCENT, PSI_SOME_HIGH_PERCENT, PSI_SOME_WATCH_PERCENT, PressureLevel,
    SWAP_IN_WATCH_PAGES_PER_SEC, Verdict, VerdictKind,
};
use crate::app::{AppState, MemoryHealth, OverviewPanel};
use crate::platform::PressureAverages;
use crate::ui::design;
use crate::ui::overview::CHART_WINDOW_SECS;

/// Rows of the Pressure and Swap activity boxes: the activity box has three lines.
pub const BOXES_HEIGHT: u16 = 5;
pub const VERDICT_BLOCK_HEIGHT: u16 = 3;

/// Sparkline bars are integers: PSI is kept in tenths of a percent.
const PSI_SCALE: f64 = 10.0;
/// A sparkline never scales its tallest bar below the watch threshold, so jitter does not
/// fill the cell and a full bar means the threshold was reached.
const PSI_SPARKLINE_FLOOR_PERCENT: f64 = PSI_SOME_WATCH_PERCENT;
const RATE_SPARKLINE_FLOOR: f64 = SWAP_IN_WATCH_PAGES_PER_SEC;

/// One sample per second, so the sparklines span the chart window.
const CHART_WINDOW_SAMPLES: usize = CHART_WINDOW_SECS as usize;

const PRESSURE_TITLE: &str = "Pressure (PSI)";
/// Says what the percentages are of, for a box wide enough to hold it.
const PRESSURE_TITLE_LONG: &str = "Pressure (PSI): % of time waiting for memory";
/// The pressure rows drop the 5 minute average before the sparkline gets narrower than this.
const MIN_PRESSURE_SPARKLINE_WIDTH: usize = 3;

/// Columns before the verdict text: the focus marker, the symbol and a space.
const VERDICT_TEXT_INDENT: u16 = 3;

const NO_RATE: &str = "--";

/// The pool figure of the activity box only shows while the sparkline keeps this width.
const MIN_SPARKLINE_WIDTH: usize = 4;

pub(super) fn symbol(level: PressureLevel) -> &'static str {
    match level {
        PressureLevel::Ok => "✓",
        PressureLevel::Watch | PressureLevel::High => "▲",
    }
}

/// The text of a verdict, one line.
pub fn verdict_message(verdict: &Verdict) -> String {
    match verdict.kind {
        VerdictKind::NoSwapInUse => "No swap in use.".to_string(),
        VerdictKind::Measuring { swap_used } => format!(
            "{} sits in swap. Measuring swap activity…",
            design::format_bytes(swap_used)
        ),
        VerdictKind::ActivityUnavailable { swap_used } => format!(
            "{} sits in swap. Swap activity is not available on this system.",
            design::format_bytes(swap_used)
        ),
        VerdictKind::IdleSwap {
            swap_used,
            pages_read_back,
            observed_secs,
        } => {
            let read_back = if pages_read_back == 0 {
                "nothing read back".to_string()
            } else {
                let unit = if pages_read_back == 1 {
                    "page"
                } else {
                    "pages"
                };
                format!("only {pages_read_back} {unit} read back")
            };
            format!(
                "{} sits in swap, {read_back} in the last {observed_secs}s. Normal.",
                design::format_bytes(swap_used)
            )
        }
        VerdictKind::SwapActive => {
            "Swap is active. Apps that were idle may lag when you switch to them.".to_string()
        }
        VerdictKind::MemoryStalling => {
            "Memory is under some pressure. Apps may stall briefly.".to_string()
        }
        VerdictKind::MemoryShort { swap_in_use: true } => {
            "Memory is short. Apps are waiting on swap.".to_string()
        }
        VerdictKind::MemoryShort { swap_in_use: false } => {
            "Memory is short, with no swap in use. Apps are stalling on reclaim.".to_string()
        }
        VerdictKind::Exhausting { minutes } => {
            format!("At this rate swap fills in ~{minutes} min.")
        }
    }
}

/// The second row of the verdict, naming the process that fills swap fastest. With less
/// width than the hints need, only the process and its rate are kept.
pub fn swap_out_message(name: &str, rate: f64, width: u16) -> String {
    let named = format!(
        "Biggest swap-out: {name} ({}).",
        design::format_rate(Some(rate))
    );
    let with_hints = format!("{named} Press 2 for processes, i to explain.");
    if with_hints.chars().count() <= usize::from(width) {
        with_hints
    } else {
        named
    }
}

/// The row under the verdict line, aligned with the verdict text; `None` when no process
/// is swapping out, or while memory is calm.
pub fn swap_out_line(state: &AppState, width: u16) -> Option<Line<'static>> {
    let (process, rate) = state.biggest_swap_out()?;
    let text_width = width.saturating_sub(VERDICT_TEXT_INDENT);
    Some(Line::from(vec![
        Span::raw(" ".repeat(usize::from(VERDICT_TEXT_INDENT))),
        Span::styled(
            swap_out_message(&process.name, rate, text_width),
            design::body(),
        ),
    ]))
}

/// Takes the leading column of a row, so moving the focus shifts nothing.
pub(super) fn focus_marker(focused: bool) -> Span<'static> {
    if focused {
        Span::styled(design::FOCUS_MARKER, design::accent())
    } else {
        Span::raw(" ")
    }
}

fn is_focused(state: &AppState, panels: &[OverviewPanel]) -> bool {
    panels.contains(&state.overview_panel)
}

fn verdict_line(verdict: &Verdict, focused: bool) -> Line<'static> {
    let style = design::pressure_level(verdict.level);
    Line::from(vec![
        focus_marker(focused),
        Span::styled(format!("{} ", symbol(verdict.level)), style),
        Span::styled(verdict_message(verdict), design::body()),
    ])
}

/// A framed verdict, for tabs with room to spare.
pub fn render_verdict_block(
    frame: &mut Frame,
    area: Rect,
    state: &AppState,
    swap_out: Option<Line<'static>>,
) {
    let Some(verdict) = &state.verdict else {
        return;
    };
    let focused = is_focused(state, &[OverviewPanel::Verdict]);
    let title = if focused {
        Span::styled(
            format!(" {} Verdict ", design::FOCUS_MARKER),
            design::accent(),
        )
    } else {
        Span::styled(" Verdict ", design::strong())
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(design::pressure_level(verdict.level));
    let mut lines = vec![verdict_line(verdict, focused)];
    lines.extend(swap_out);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

pub fn render_verdict_line(frame: &mut Frame, area: Rect, state: &AppState) {
    if let Some(verdict) = &state.verdict {
        let focused = is_focused(state, &[OverviewPanel::Verdict]);
        frame.render_widget(Paragraph::new(verdict_line(verdict, focused)), area);
    }
}

/// The pressure and activity boxes collapsed onto one line.
pub fn render_metrics_line(frame: &mut Frame, area: Rect, state: &AppState) {
    let line = metrics_line(
        &state.health,
        state.overview_panel,
        zswap_enabled(state),
        usize::from(area.width),
    );
    frame.render_widget(Paragraph::new(line), area);
}

fn zswap_enabled(state: &AppState) -> bool {
    state.zswap.as_ref().is_some_and(|zswap| zswap.enabled)
}

/// The marker sits in front of the segment of the focused panel: `PSI` or `swap in`.
/// With zswap on, the swap counters only see the disk, so the line says so and adds the
/// pool's own rates. What does not fit in `width` is left out, major faults first.
fn metrics_line(
    health: &MemoryHealth,
    focus: OverviewPanel,
    zswap_enabled: bool,
    width: usize,
) -> Line<'static> {
    let mut spans = vec![
        focus_marker(focus == OverviewPanel::Pressure),
        Span::styled("PSI ", design::dim()),
    ];
    match &health.pressure {
        Some(pressure) => {
            spans.push(Span::styled("some ", design::dim()));
            spans.push(psi_value(
                pressure.some.avg10,
                PSI_SOME_WATCH_PERCENT,
                PSI_SOME_HIGH_PERCENT,
            ));
            spans.push(Span::styled("  full ", design::dim()));
            spans.push(psi_value(
                pressure.full.avg10,
                PSI_FULL_HIGH_PERCENT,
                PSI_FULL_HIGH_PERCENT,
            ));
        }
        None => spans.push(Span::styled("unavailable", design::dim())),
    }
    spans.push(Span::styled("  ", design::dim()));
    spans.push(focus_marker(focus == OverviewPanel::Activity));
    let in_label = if zswap_enabled {
        "disk in "
    } else {
        "swap in "
    };
    spans.push(Span::styled(in_label, design::dim()));
    let latest = health.activity.map(|activity| activity.latest);
    spans.push(rate_value(
        latest.map(|rates| rates.swap_in),
        Some(SWAP_IN_WATCH_PAGES_PER_SEC),
    ));
    spans.push(Span::styled("  out ", design::dim()));
    spans.push(rate_value(latest.map(|rates| rates.swap_out), None));
    let unit = Span::styled(" pg/s", design::dim());
    let mut pool_left_out = false;
    let pool = health
        .zswap
        .filter(|_| zswap_enabled)
        .map(|activity| activity.latest);
    if let Some(pool) = pool {
        let pool_spans = vec![
            Span::styled("  pool in ", design::dim()),
            rate_value(Some(pool.load), None),
            Span::styled("  out ", design::dim()),
            rate_value(Some(pool.store), None),
        ];
        pool_left_out = !push_if_fits(&mut spans, pool_spans, width.saturating_sub(unit.width()));
    }
    spans.push(unit);
    let faults = vec![
        Span::styled("   faults ", design::dim()),
        rate_value(latest.map(|rates| rates.major_faults), None),
        Span::styled("/s", design::dim()),
    ];
    if !zswap_enabled {
        spans.extend(faults);
    } else if !pool_left_out {
        push_if_fits(&mut spans, faults, width);
    }
    Line::from(spans)
}

/// Whether `extra` fitted in `width` and was appended.
fn push_if_fits(spans: &mut Vec<Span<'static>>, extra: Vec<Span<'static>>, width: usize) -> bool {
    let used: usize = spans.iter().chain(&extra).map(Span::width).sum();
    let fits = used <= width;
    if fits {
        spans.extend(extra);
    }
    fits
}

fn psi_value(percent: f64, watch: f64, high: f64) -> Span<'static> {
    Span::styled(
        format!("{percent:.1}%"),
        design::threshold(percent, watch, high),
    )
}

fn rate_value(rate: Option<f64>, watch: Option<f64>) -> Span<'static> {
    match rate {
        Some(rate) => Span::styled(
            format_rate(rate),
            watch.map_or_else(design::strong, |watch| {
                design::threshold(rate, watch, f64::INFINITY)
            }),
        ),
        None => Span::styled(NO_RATE, design::dim()),
    }
}

/// Pages per second, with a `k` above a thousand.
pub(super) fn format_rate(rate: f64) -> String {
    if rate >= 1000.0 {
        format!("{:.1}k", rate / 1000.0)
    } else {
        format!("{rate:.0}")
    }
}

pub fn render_boxes(frame: &mut Frame, area: Rect, state: &AppState) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);
    render_pressure_box(
        frame,
        columns[0],
        &state.health,
        is_focused(state, &[OverviewPanel::Pressure]),
    );
    render_activity_box(
        frame,
        columns[1],
        &state.health,
        is_focused(state, &[OverviewPanel::Activity]),
        zswap_enabled(state),
    );
}

fn titled_box(title: &str, focused: bool) -> Block<'static> {
    let (title, border) = if focused {
        (
            Span::styled(
                format!(" {} {title} ", design::FOCUS_MARKER),
                design::accent(),
            ),
            design::border_focus(),
        )
    } else {
        (
            Span::styled(format!(" {title} "), design::strong()),
            design::dim(),
        )
    };
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(border)
}

fn render_pressure_box(frame: &mut Frame, area: Rect, health: &MemoryHealth, focused: bool) {
    // Borders, the spaces around the title and the focus marker.
    let title_fits = PRESSURE_TITLE_LONG.len() + 6 <= usize::from(area.width);
    let title = if title_fits {
        PRESSURE_TITLE_LONG
    } else {
        PRESSURE_TITLE
    };
    let block = titled_box(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(pressure) = &health.pressure else {
        let unavailable = vec![
            Line::styled(" PSI unavailable", design::warning()),
            Line::styled(" needs kernel 4.20+ with CONFIG_PSI", design::dim()),
        ];
        frame.render_widget(Paragraph::new(unavailable), inner);
        return;
    };
    let rows = row_areas(inner, 2);
    let (some_row, full_row) = (rows[0], rows[1]);
    render_pressure_row(
        frame,
        some_row,
        "some task",
        &pressure.some,
        (PSI_SOME_WATCH_PERCENT, PSI_SOME_HIGH_PERCENT),
        &health.some_avg10,
    );
    render_pressure_row(
        frame,
        full_row,
        "all tasks",
        &pressure.full,
        (PSI_FULL_HIGH_PERCENT, PSI_FULL_HIGH_PERCENT),
        &health.full_avg10,
    );
}

fn render_pressure_row(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    averages: &PressureAverages,
    (watch, high): (f64, f64),
    series: &Series,
) {
    let level = if averages.avg10 >= high {
        PressureLevel::High
    } else if averages.avg10 >= watch {
        PressureLevel::Watch
    } else {
        PressureLevel::Ok
    };
    let style = design::threshold(averages.avg10, watch, high);
    let left = Line::from(vec![
        Span::styled(format!(" {label}"), design::dim()),
        Span::styled(format!("{:>6}", format!("{:.1}%", averages.avg10)), style),
        Span::styled(format!(" {:<5}  ", level.label()), style),
    ]);
    let minute = format!("  60s {:.1}% ", averages.avg60);
    let both = format!("{minute} 5m {:.1}% ", averages.avg300);
    let room = usize::from(area.width).saturating_sub(left.width());
    let history = if both.len() + MIN_PRESSURE_SPARKLINE_WIDTH <= room {
        both
    } else if minute.len() <= room {
        minute
    } else {
        String::new()
    };
    let right = Line::styled(history, design::dim());
    render_metric_row(frame, area, left, right, |width| {
        sparkline_values(series, width, PSI_SCALE, PSI_SPARKLINE_FLOOR_PERCENT)
    });
}

/// With zswap on, `pswpin` and `pswpout` leave out the traffic of the pool, so `in` and
/// `out` say they are the disk side and the pool's own rate follows.
fn render_activity_box(
    frame: &mut Frame,
    area: Rect,
    health: &MemoryHealth,
    focused: bool,
    zswap_enabled: bool,
) {
    let block = titled_box("Swap activity", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = row_areas(inner, 3);
    let latest = health.activity.as_ref().map(|activity| activity.latest);
    let pool = health
        .zswap
        .filter(|_| zswap_enabled)
        .map(|activity| activity.latest);
    let (in_label, out_label) = if zswap_enabled {
        ("in from disk", "out to disk")
    } else {
        ("in", "out")
    };
    let lines = [
        (
            in_label,
            "pg/s",
            latest.map(|rates| rates.swap_in),
            Some(SWAP_IN_WATCH_PAGES_PER_SEC),
            &health.swap_in,
            pool.map(|rates| rates.load),
        ),
        (
            out_label,
            "pg/s",
            latest.map(|rates| rates.swap_out),
            None,
            &health.swap_out,
            pool.map(|rates| rates.store),
        ),
        (
            "major faults",
            "/s",
            latest.map(|rates| rates.major_faults),
            None,
            &health.major_faults,
            None,
        ),
    ];
    let pool_text = |rate: f64| format!("  pool {} ", format_rate(rate));
    let pool_width = lines
        .iter()
        .filter_map(|(.., pool_rate)| pool_rate.map(|rate| pool_text(rate).len()))
        .max()
        .unwrap_or(0);
    for (row, (label, unit, rate, watch, series, pool_rate)) in rows.iter().zip(lines) {
        let mut left = vec![Span::styled(format!(" {label:<13}"), design::dim())];
        let value = rate_value(rate, watch);
        left.push(Span::styled(format!("{:>6}", value.content), value.style));
        left.push(Span::styled(format!(" {unit:<4}  "), design::dim()));
        let left = Line::from(left);
        let pool_figure = pool_rate.map_or_else(String::new, pool_text);
        let right = Line::styled(format!("{pool_figure:<pool_width$}"), design::dim());
        let fits = left.width() + right.width() + MIN_SPARKLINE_WIDTH <= usize::from(row.width);
        let right = if fits { right } else { Line::default() };
        render_metric_row(frame, *row, left, right, |width| {
            sparkline_values(series, width, 1.0, RATE_SPARKLINE_FLOOR)
        });
    }
}

fn row_areas(inner: Rect, count: u16) -> Vec<Rect> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints(vec![Constraint::Length(1); usize::from(count)])
        .split(inner)
        .to_vec()
}

/// `left` text, then a sparkline taking the width the texts leave, then `right` text.
fn render_metric_row(
    frame: &mut Frame,
    area: Rect,
    left: Line<'static>,
    right: Line<'static>,
    sparkline_values: impl FnOnce(usize) -> (Vec<u64>, u64),
) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(u16::try_from(left.width()).unwrap_or(u16::MAX)),
            Constraint::Min(0),
            Constraint::Length(u16::try_from(right.width()).unwrap_or(u16::MAX)),
        ])
        .split(area);
    frame.render_widget(Paragraph::new(left), columns[0]);
    let (values, max) = sparkline_values(usize::from(columns[1].width));
    frame.render_widget(
        Sparkline::default()
            .data(&values)
            .max(max)
            .direction(RenderDirection::RightToLeft)
            .style(design::sparkline()),
        columns[1],
    );
    frame.render_widget(Paragraph::new(right), columns[2]);
}

/// The chart window of samples squeezed into `width` bars, each the peak of the samples it
/// covers. Newest first, because the sparkline draws right to left. Values are scaled to
/// integers, with the tallest bar at least `floor`.
fn sparkline_values(series: &Series, width: usize, scale: f64, floor: f64) -> (Vec<u64>, u64) {
    let samples: Vec<f64> = series.recent(CHART_WINDOW_SAMPLES).collect();
    let bars = samples.len().min(width);
    let peaks: Vec<f64> = (0..bars)
        .map(|bar| {
            let end = samples.len() - bar * samples.len() / bars;
            let start = samples.len() - (bar + 1) * samples.len() / bars;
            samples[start..end].iter().copied().fold(0.0, f64::max)
        })
        .collect();
    let tallest = peaks.iter().copied().fold(floor, f64::max);
    let values = peaks.iter().map(|peak| to_bar(*peak * scale)).collect();
    (values, to_bar(tallest * scale))
}

fn to_bar(value: f64) -> u64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is clamped to be non-negative and a bar height needs no more precision"
    )]
    let bar = value.max(0.0).round() as u64;
    bar
}

/// The badge shown on the tab bar; nothing until the first snapshot.
pub fn badge(state: &AppState, width: u16) -> Option<Line<'static>> {
    let verdict = state.verdict.as_ref()?;
    let style = design::pressure_level(verdict.level);
    let word = verdict.level.label();
    let text = if width >= BADGE_LONG_MIN_WIDTH {
        format!(" ● pressure: {word} ")
    } else {
        format!(" ● {word} ")
    };
    Some(Line::styled(text, style).right_aligned())
}

/// Below this width the badge drops the word "pressure".
const BADGE_LONG_MIN_WIDTH: u16 = 60;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::memory_health::MemoryHealth;
    use crate::platform::{KernelMemoryStats, VmCounters};
    use rstest::rstest;
    use std::time::{Duration, Instant};

    const GIB: u64 = 1024 * 1024 * 1024;

    fn verdict(level: PressureLevel, kind: VerdictKind) -> Verdict {
        Verdict { level, kind }
    }

    #[rstest]
    #[case::no_swap(VerdictKind::NoSwapInUse, "No swap in use.")]
    #[case::measuring(
        VerdictKind::Measuring { swap_used: 2 * GIB },
        "2 GiB sits in swap. Measuring swap activity…"
    )]
    #[case::idle_nothing_read_back(
        VerdictKind::IdleSwap { swap_used: 2 * GIB, pages_read_back: 0, observed_secs: 60 },
        "2 GiB sits in swap, nothing read back in the last 60s. Normal."
    )]
    #[case::idle_a_few_pages(
        VerdictKind::IdleSwap { swap_used: 2 * GIB, pages_read_back: 37, observed_secs: 12 },
        "2 GiB sits in swap, only 37 pages read back in the last 12s. Normal."
    )]
    #[case::idle_one_page(
        VerdictKind::IdleSwap { swap_used: 2 * GIB, pages_read_back: 1, observed_secs: 5 },
        "2 GiB sits in swap, only 1 page read back in the last 5s. Normal."
    )]
    #[case::swap_active(
        VerdictKind::SwapActive,
        "Swap is active. Apps that were idle may lag when you switch to them."
    )]
    #[case::stalling(
        VerdictKind::MemoryStalling,
        "Memory is under some pressure. Apps may stall briefly."
    )]
    #[case::short_with_swap(
        VerdictKind::MemoryShort { swap_in_use: true },
        "Memory is short. Apps are waiting on swap."
    )]
    #[case::short_without_swap(
        VerdictKind::MemoryShort { swap_in_use: false },
        "Memory is short, with no swap in use. Apps are stalling on reclaim."
    )]
    #[case::activity_unavailable(
        VerdictKind::ActivityUnavailable { swap_used: 2 * GIB },
        "2 GiB sits in swap. Swap activity is not available on this system."
    )]
    #[case::exhausting(
        VerdictKind::Exhausting { minutes: 7 },
        "At this rate swap fills in ~7 min."
    )]
    fn each_verdict_has_its_fixed_text(#[case] kind: VerdictKind, #[case] expected: &str) {
        assert_eq!(verdict_message(&verdict(PressureLevel::Ok, kind)), expected);
    }

    const TWELVE_MIB_PER_SEC: f64 = 12.0 * 1024.0 * 1024.0;

    #[rstest]
    #[case::room_for_the_hints(
        100,
        "Biggest swap-out: insync (+12 MiB/s). Press 2 for processes, i to explain."
    )]
    #[case::just_enough_room(
        74,
        "Biggest swap-out: insync (+12 MiB/s). Press 2 for processes, i to explain."
    )]
    #[case::one_column_short(73, "Biggest swap-out: insync (+12 MiB/s).")]
    #[case::very_narrow(10, "Biggest swap-out: insync (+12 MiB/s).")]
    fn the_swap_out_line_drops_the_hints_when_they_do_not_fit(
        #[case] width: u16,
        #[case] expected: &str,
    ) {
        assert_eq!(
            swap_out_message("insync", TWELVE_MIB_PER_SEC, width),
            expected
        );
    }

    #[rstest]
    #[case::zero(0.0, "0")]
    #[case::rounds(339.6, "340")]
    #[case::just_under_a_thousand(999.0, "999")]
    #[case::a_thousand(1000.0, "1.0k")]
    #[case::thousands(1234.0, "1.2k")]
    fn rates_are_shortened_above_a_thousand(#[case] rate: f64, #[case] expected: &str) {
        assert_eq!(format_rate(rate), expected);
    }

    fn series_of(values: &[u64]) -> Series {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        let mut swap_in = 0;
        health.push(
            start,
            &KernelMemoryStats {
                counters: Some(VmCounters {
                    swap_in,
                    swap_out: 0,
                    major_faults: 0,
                }),
                ..KernelMemoryStats::default()
            },
            100,
        );
        for (second, value) in (1..).zip(values) {
            swap_in += *value;
            health.push(
                start + Duration::from_secs(second),
                &KernelMemoryStats {
                    counters: Some(VmCounters {
                        swap_in,
                        swap_out: 0,
                        major_faults: 0,
                    }),
                    ..KernelMemoryStats::default()
                },
                100,
            );
        }
        health.swap_in
    }

    #[test]
    fn sparkline_values_are_newest_first() {
        let series = series_of(&[1, 2, 3, 4]);

        let (values, _) = sparkline_values(&series, 10, 1.0, 0.0);

        assert_eq!(values, vec![4, 3, 2, 1]);
    }

    #[test]
    fn a_narrow_sparkline_keeps_the_peak_of_each_group_of_samples() {
        let series = series_of(&[1, 9, 2, 3, 8, 4, 5]);

        let (values, _) = sparkline_values(&series, 3, 1.0, 0.0);

        assert_eq!(values, vec![5, 8, 9]);
    }

    #[test]
    fn the_whole_window_fills_the_whole_width_even_when_it_does_not_divide_evenly() {
        let samples: Vec<u64> = (1..=120).collect();
        let series = series_of(&samples);

        let (values, _) = sparkline_values(&series, 23, 1.0, 0.0);

        assert_eq!(values.len(), 23);
        assert_eq!(values[0], 120);
        assert!(
            values.windows(2).all(|pair| pair[0] >= pair[1]),
            "{values:?}"
        );
        assert!(values[22] >= 5, "the oldest bar covers the oldest samples");
    }

    #[test]
    fn a_zero_width_sparkline_has_no_bars() {
        let series = series_of(&[1, 2]);

        let (values, _) = sparkline_values(&series, 0, 1.0, 0.0);

        assert!(values.is_empty());
    }

    #[rstest]
    #[case::quiet_data_keeps_the_floor(&[1, 2], 10)]
    #[case::taller_data_wins(&[30, 2], 30)]
    fn the_tallest_bar_is_never_below_the_floor(#[case] samples: &[u64], #[case] expected: u64) {
        let series = series_of(samples);

        let (_, tallest) = sparkline_values(&series, 10, 1.0, 10.0);

        assert_eq!(tallest, expected);
    }

    #[test]
    fn the_scale_turns_tenths_of_a_percent_into_whole_bars() {
        let series = series_of(&[3]);

        let (values, tallest) = sparkline_values(&series, 10, 10.0, 5.0);

        assert_eq!((values, tallest), (vec![30], 50));
    }
}
