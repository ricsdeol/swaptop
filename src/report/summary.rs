//! The closing `summary` line: figures over every collection of the run, one a second, so a
//! peak between two samples still counts.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::lines::{VerdictLine, percent_of, round, swap_setup, verdict_line};
use crate::app::verdict::{PressureLevel, VerdictKind};
use crate::app::{AppState, RuleId, Verdict, advise};
use crate::platform::ZswapStatus;

#[derive(Debug, Serialize)]
pub struct Summary {
    pub samples: u32,
    pub collections: u32,
    pub elapsed_seconds: f64,
    /// True when a signal ended the run before every planned sample.
    pub interrupted: bool,
    pub ram: Option<UsageStats>,
    pub swap: Option<UsageStats>,
    pub worst_verdict: Option<WorstVerdict>,
    pub max_pressure: Option<MaxPressure>,
    pub max_swap_in_pages_per_sec: Option<f64>,
    pub max_swap_out_pages_per_sec: Option<f64>,
    /// Processes whose swap grew the most between their first and last collection.
    pub top_swap_growth: Vec<SwapGrowth>,
    /// `null` when the system has no zswap module.
    pub zswap: Option<ZswapSummary>,
    /// Every swap setup rule that applied in some collection, with its latest text.
    pub advice: Vec<AdviceLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdviceLine {
    pub id: &'static str,
    pub setup: &'static str,
    pub evidence: String,
    pub prescription: String,
    pub cost: String,
    pub source: &'static str,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ZswapSummary {
    pub max_pool_bytes: Option<u64>,
    pub max_pool_used_percent: Option<f64>,
    /// Pages written back between the first and the last collection; `null` before kernel 6.8.
    pub written_back_pages: Option<u64>,
}

#[derive(Debug, Default)]
struct ZswapAccumulator {
    max_pool: Option<u64>,
    max_pool_used_percent: Option<f64>,
    first_written_back: Option<u64>,
    last_written_back: Option<u64>,
}

impl ZswapAccumulator {
    fn observe(&mut self, zswap: &ZswapStatus) {
        self.max_pool = self.max_pool.max(zswap.pool);
        if let Some(percent) = zswap.pool_used_percent() {
            self.max_pool_used_percent = Some(max_of(self.max_pool_used_percent, percent));
        }
        let written_back = zswap
            .counters
            .and_then(|counters| counters.written_back_pages);
        // A counter that went backwards restarts the baseline, as the rates do.
        let went_backwards = written_back
            .zip(self.last_written_back)
            .is_some_and(|(current, last)| current < last);
        self.first_written_back = if went_backwards {
            written_back
        } else {
            self.first_written_back.or(written_back)
        };
        self.last_written_back = written_back.or(self.last_written_back);
    }

    fn summary(&self) -> ZswapSummary {
        ZswapSummary {
            max_pool_bytes: self.max_pool,
            max_pool_used_percent: self.max_pool_used_percent.map(|percent| round(percent, 2)),
            written_back_pages: self
                .last_written_back
                .zip(self.first_written_back)
                .and_then(|(last, first)| last.checked_sub(first)),
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct UsageStats {
    pub total_bytes: u64,
    pub min_used_bytes: u64,
    pub max_used_bytes: u64,
    pub avg_used_bytes: u64,
    pub max_used_percent: f64,
}

#[derive(Debug, Serialize)]
pub struct WorstVerdict {
    #[serde(flatten)]
    pub verdict: VerdictLine,
    /// When it was first seen.
    pub elapsed_seconds: f64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct MaxPressure {
    pub some_avg10_percent: f64,
    pub full_avg10_percent: f64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct SwapGrowth {
    pub pid: u32,
    pub name: String,
    pub user: Option<String>,
    pub first_swap_bytes: u64,
    pub last_swap_bytes: u64,
    pub growth_bytes: u64,
}

#[derive(Debug, Default)]
struct UsageAccumulator {
    total: u64,
    min_used: u64,
    max_used: u64,
    /// The highest share of each collection's own total, since swap can be added mid-run.
    max_used_percent: f64,
    used_sum: u128,
    count: u64,
}

impl UsageAccumulator {
    fn observe(&mut self, total: u64, used: u64) {
        if self.count == 0 {
            self.min_used = used;
        }
        self.total = total;
        self.min_used = self.min_used.min(used);
        self.max_used = self.max_used.max(used);
        self.max_used_percent = self.max_used_percent.max(percent_of(used, total));
        self.used_sum += u128::from(used);
        self.count += 1;
    }

    fn stats(&self) -> Option<UsageStats> {
        let average = self.used_sum.checked_div(u128::from(self.count))?;
        Some(UsageStats {
            total_bytes: self.total,
            min_used_bytes: self.min_used,
            max_used_bytes: self.max_used,
            avg_used_bytes: u64::try_from(average).unwrap_or(u64::MAX),
            max_used_percent: self.max_used_percent,
        })
    }
}

#[derive(Debug)]
struct ProcessSwap {
    name: String,
    user: Option<String>,
    first_swap: u64,
    last_swap: u64,
    /// The collection that last listed it, to forget exited processes that never grew.
    last_seen: u32,
}

#[derive(Debug, Default)]
pub struct SummaryBuilder {
    collections: u32,
    ram: UsageAccumulator,
    swap: UsageAccumulator,
    worst_verdict: Option<(Verdict, f64)>,
    max_pressure: Option<(f64, f64)>,
    max_swap_in: Option<f64>,
    max_swap_out: Option<f64>,
    zswap: Option<ZswapAccumulator>,
    /// Keyed by pid and start time, so a reused pid counts as another process; a name change
    /// under the same key (for example after exec, or a reused pid whose start time is unknown)
    /// starts the count again.
    processes: HashMap<(u32, u64), ProcessSwap>,
    /// Ordered by rule.
    advice: BTreeMap<RuleId, AdviceLine>,
}

impl SummaryBuilder {
    pub fn observe(&mut self, state: &AppState, elapsed_seconds: f64) {
        self.collections += 1;
        if let Some(usage) = &state.current {
            self.ram.observe(usage.ram.total, usage.ram.used);
            self.swap.observe(usage.swap.total, usage.swap.used);
        }
        if let Some(verdict) = state.verdict {
            let is_worse = self
                .worst_verdict
                .is_none_or(|(worst, _)| rank(verdict) > rank(worst));
            if is_worse {
                self.worst_verdict = Some((verdict, elapsed_seconds));
            }
        }
        if let Some(pressure) = state.health.pressure {
            let (some, full) = self.max_pressure.unwrap_or_default();
            self.max_pressure =
                Some((some.max(pressure.some.avg10), full.max(pressure.full.avg10)));
        }
        if let Some(activity) = &state.health.activity {
            self.max_swap_in = Some(max_of(self.max_swap_in, activity.latest.swap_in));
            self.max_swap_out = Some(max_of(self.max_swap_out, activity.latest.swap_out));
        }
        for advice in advise(state) {
            let line = AdviceLine {
                id: advice.rule.id(),
                setup: swap_setup(state),
                evidence: advice.evidence,
                prescription: advice.prescription,
                cost: advice.cost,
                source: advice.source,
            };
            self.advice.insert(advice.rule, line);
        }
        if let Some(zswap) = &state.zswap {
            self.zswap.get_or_insert_default().observe(zswap);
        }
        let collection = self.collections;
        for process in state.processes() {
            let first_sight = || ProcessSwap {
                name: process.name.clone(),
                user: known_user(&process.user),
                first_swap: process.swap,
                last_swap: process.swap,
                last_seen: collection,
            };
            let seen = self
                .processes
                .entry((process.pid, process.start_time))
                .or_insert_with(first_sight);
            if seen.name == process.name {
                seen.last_swap = process.swap;
                seen.last_seen = collection;
            } else {
                *seen = first_sight();
            }
        }
        self.processes
            .retain(|_, seen| seen.last_seen == collection || seen.last_swap > seen.first_swap);
    }

    pub fn line(
        &self,
        samples: u32,
        elapsed_seconds: f64,
        interrupted: bool,
        top: u32,
    ) -> super::ReportLine {
        super::ReportLine::Summary(Summary {
            samples,
            collections: self.collections,
            elapsed_seconds: round(elapsed_seconds, 3),
            interrupted,
            ram: self.ram.stats(),
            swap: self.swap.stats(),
            worst_verdict: self
                .worst_verdict
                .map(|(verdict, elapsed_seconds)| WorstVerdict {
                    verdict: verdict_line(verdict),
                    elapsed_seconds: round(elapsed_seconds, 3),
                }),
            max_pressure: self.max_pressure.map(|(some, full)| MaxPressure {
                some_avg10_percent: some,
                full_avg10_percent: full,
            }),
            max_swap_in_pages_per_sec: self.max_swap_in.map(|rate| round(rate, 2)),
            max_swap_out_pages_per_sec: self.max_swap_out.map(|rate| round(rate, 2)),
            top_swap_growth: self.top_swap_growth(top),
            zswap: self.zswap.as_ref().map(ZswapAccumulator::summary),
            advice: self.advice.values().cloned().collect(),
        })
    }

    /// Growth ties go to the lower pid, so the order does not depend on the hash map.
    fn top_swap_growth(&self, top: u32) -> Vec<SwapGrowth> {
        let mut growing: Vec<SwapGrowth> = self
            .processes
            .iter()
            .filter(|(_, seen)| seen.last_swap > seen.first_swap)
            .map(|((pid, _), seen)| SwapGrowth {
                pid: *pid,
                name: seen.name.clone(),
                user: seen.user.clone(),
                first_swap_bytes: seen.first_swap,
                last_swap_bytes: seen.last_swap,
                growth_bytes: seen.last_swap - seen.first_swap,
            })
            .collect();
        growing.sort_by(|left, right| {
            right
                .growth_bytes
                .cmp(&left.growth_bytes)
                .then(left.pid.cmp(&right.pid))
        });
        growing.truncate(usize::try_from(top).unwrap_or(usize::MAX));
        growing
    }
}

/// `measuring` is no assessment yet, so any real verdict of the same level replaces it.
fn rank(verdict: Verdict) -> u8 {
    match (verdict.level, verdict.kind) {
        (_, VerdictKind::Measuring { .. }) => 0,
        (PressureLevel::Ok, _) => 1,
        (PressureLevel::Watch, _) => 2,
        (PressureLevel::High, _) => 3,
    }
}

/// The user name, or `None` when the uid did not resolve (the reader leaves it empty).
pub fn known_user(user: &str) -> Option<String> {
    (!user.is_empty()).then(|| user.to_string())
}

fn max_of(current: Option<f64>, candidate: f64) -> f64 {
    current.map_or(candidate, |current| current.max(candidate))
}
