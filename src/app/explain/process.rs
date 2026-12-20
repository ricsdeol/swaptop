use super::{
    Assessment, CONFUSING_TERMS, Explanation, HOW_IT_ADDS_UP, RIGHT_NOW, SOURCES, Section,
    WHAT_IT_IS, WHAT_TO_DO, gone, percent,
};
use crate::app::AppState;
use crate::app::verdict::PressureLevel;
use crate::format::{NOTICEABLE_RATE_BYTES_PER_SEC, format_bytes, format_signed_rate};
use crate::platform::ProcessRow;

pub(super) fn explain_process(state: &AppState, pid: u32) -> Explanation {
    let Some(process) = state.processes().iter().find(|process| process.pid == pid) else {
        return gone(format!("PID {pid}"), "process", "the process table");
    };
    let rate = state.process_swap_rate(pid);
    let verdict_level = state
        .verdict
        .map_or(PressureLevel::Ok, |verdict| verdict.level);
    let assessment = process_assessment(process, rate, verdict_level);
    let growing_under_pressure = assessment.level != PressureLevel::Ok;

    let total = process.swap.saturating_add(process.rss);
    let mut numbers = vec![format!(
        "Swap {} + RSS {} = {} of memory the process is using in all; {}% of it sits in swap.",
        format_bytes(process.swap),
        format_bytes(process.rss),
        format_bytes(total),
        percent(process.swap, total)
    )];
    numbers.push(match rate {
        Some(rate) => format!(
            "Swap \u{394} {} = (its swap now \u{2212} its swap one sample ago) \u{f7} the seconds between them.",
            format_signed_rate(rate)
        ),
        None => "Swap \u{394} is (its swap now \u{2212} its swap one sample ago) \u{f7} the seconds between them. It needs two recent samples, so it shows a dash for now.".to_string(),
    });

    let mut terms = vec![
        "Swap \u{394} is how fast its swap changes, not how much is swapped: a large swap with a \u{394} of zero is idle memory parked out of the way, which is harmless.".to_string(),
        "RSS (resident set size) counts pages in RAM, including shared ones, so several processes can count the same page.".to_string(),
    ];
    if let Some(score) = process.oom_score {
        terms.push(format!(
            "OOM score {score} comes from how much memory the process uses, relative to the memory the killer may free, plus its oom_score_adj (-1000 to 1000), so it can go above 1000. When RAM and swap run out, the kernel's out-of-memory killer ends the highest score first."
        ));
    }

    let actions = if growing_under_pressure {
        vec![format!(
            "Closing or restarting {} gives back its swap and its RAM. Enter opens the detail, where k ends it (swaptop asks first).",
            process.name
        )]
    } else {
        vec!["Nothing is needed. Pages that sit idle in swap cost nothing until the process uses them.".to_string()]
    };

    Explanation {
        title: format!("{} (PID {pid})", process.name),
        summary: vec![swap_and_rss(process), swap_trend(rate)],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["Each row is one process. Swap is the part of its memory the kernel moved out to swap; RSS is the part that is in RAM now.".to_string()],
            ),
            Section::new(HOW_IT_ADDS_UP, numbers),
            Section::new(RIGHT_NOW, oom_note(state, process).into_iter().collect()),
            Section::new(CONFUSING_TERMS, terms),
            Section::new(WHAT_TO_DO, actions),
            Section::new(
                SOURCES,
                vec![
                    "Swap and RSS: the VmSwap and VmRSS lines of /proc/<pid>/status. OOM score: /proc/<pid>/oom_score.".to_string(),
                    "Swap \u{394}: computed by swaptop from the last two samples of VmSwap.".to_string(),
                ],
            ),
        ],
    }
}

pub(super) fn swap_and_rss(process: &ProcessRow) -> String {
    if process.swap == 0 {
        format!(
            "Nothing of this process is in swap. {} of it is in RAM.",
            format_bytes(process.rss)
        )
    } else {
        format!(
            "{} of this process sits in swap and {} is in RAM.",
            format_bytes(process.swap),
            format_bytes(process.rss)
        )
    }
}

pub(super) fn swap_trend(rate: Option<f64>) -> String {
    match rate {
        None => "Its swap rate needs two recent samples, so it shows a dash for now.".to_string(),
        Some(rate) if rate >= NOTICEABLE_RATE_BYTES_PER_SEC => {
            format!(
                "Its swap is growing by {}/s.",
                human_bytes::human_bytes(rate)
            )
        }
        Some(rate) if rate <= -NOTICEABLE_RATE_BYTES_PER_SEC => format!(
            "Its swap is shrinking by {}/s: pages are coming back to RAM.",
            human_bytes::human_bytes(rate.abs())
        ),
        Some(_) => "Its swap is steady.".to_string(),
    }
}

/// Said only when the process has the highest score among those listed: a fixed score
/// threshold would be a guess, being the first the kernel would pick is a fact.
pub(super) fn oom_note(state: &AppState, process: &ProcessRow) -> Option<String> {
    let score = process.oom_score?;
    let mut text = format!(
        "OOM score {score}: the higher it is, the sooner the kernel's out-of-memory killer picks it."
    );
    let highest = score > 0
        && state
            .processes()
            .iter()
            .filter(|other| other.pid != process.pid)
            .all(|other| {
                other
                    .oom_score
                    .is_some_and(|other_score| other_score < score)
            });
    if highest && state.processes().len() > 1 {
        text.push_str(" It has the highest score of the listed processes.");
    }
    Some(text)
}

pub(super) fn process_assessment(
    process: &ProcessRow,
    rate: Option<f64>,
    verdict_level: PressureLevel,
) -> Assessment {
    let growing = rate.is_some_and(|rate| rate >= NOTICEABLE_RATE_BYTES_PER_SEC);
    if growing && verdict_level != PressureLevel::Ok {
        Assessment::new(
            verdict_level,
            "Its swap is growing while memory is under pressure: this is one of the processes being pushed out.",
        )
    } else if growing {
        Assessment::ok(
            "Its swap is growing, but memory is calm: the kernel is parking pages it does not need.",
        )
    } else if process.swap > 0 {
        Assessment::ok(
            "Not a problem: pages that sit idle in swap cost nothing until they are used.",
        )
    } else {
        Assessment::ok("Nothing to worry about.")
    }
}
