use super::{
    Assessment, CONFUSING_TERMS, Explanation, HOW_IT_ADDS_UP, RIGHT_NOW, SOURCES, Section,
    WHAT_IT_IS, WHAT_TO_DO,
};
use crate::app::verdict::PressureLevel;
use crate::app::{Advice, AppState, suggestion_for};
use crate::platform::{SwapKind, TunableId, tuning::TunableSource};

const SWAPTOP_CONF: &str = "/etc/sysctl.d/90-swaptop.conf";

pub(super) fn explain_tunable(state: &AppState, id: TunableId) -> Explanation {
    let tunable = id.tunable();
    let Some(snapshot) = state.tuning.snapshot() else {
        return super::waiting(tunable.name);
    };
    let has_zram = state
        .devices
        .iter()
        .any(|device| device.active && device.kind == SwapKind::Zram);
    let has_zswap = state.zswap.as_ref().is_some_and(|zswap| zswap.enabled);
    let (summary, note) = tunable.explanation(has_zram, has_zswap);
    let reading = snapshot.reading(id);
    let current = reading.and_then(|reading| reading.current.as_deref());
    let persisted = reading.and_then(|reading| reading.persisted.as_ref());
    let is_sysctl = tunable.source == TunableSource::Sysctl;

    let differs = is_sysctl
        && current
            .zip(persisted)
            .is_some_and(|(current, persisted)| current != persisted.value);
    let assessment = match (current, persisted) {
        (None, _) => Assessment::ok(format!(
            "{} is not available on this kernel, so there is nothing to judge.",
            tunable.name
        )),
        (Some(current), Some(persisted)) if differs => Assessment::new(
            PressureLevel::Watch,
            format!(
                "The live value is {current} but {} sets {} for the next boot: after a reboot it becomes {}.",
                persisted.origin_label(),
                persisted.value,
                persisted.value
            ),
        ),
        (Some(current), _) if tunable.default.parse::<i64>().is_err() => Assessment::ok(format!(
            "{current}. The default is \"{}\", which the kernel computes or the build decides, so there is no fixed value to compare it with. There is no right value in general: it depends on the workload.",
            tunable.default
        )),
        (Some(current), _) if current == tunable.default => Assessment::ok(format!(
            "At the kernel default ({current}). There is no right value in general: it depends on the workload."
        )),
        (Some(current), _) => Assessment::ok(format!(
            "{current}, not the default {}. That is a choice, not a fault: nothing here says which value is best for your workload.",
            tunable.default
        )),
    };

    let assessment = match suggestion_for(state, id) {
        Some(Advice {
            suggestion: Some(change),
            evidence,
            source,
            ..
        }) => {
            let mut text = format!("Suggested {}: {evidence}. Source: {source}.", change.value);
            if differs {
                text = format!("{text} {}", assessment.text);
            }
            Assessment::new(PressureLevel::Watch, text)
        }
        _ => assessment,
    };

    let mut numbers = vec![format!(
        "Current {}. Default {}.{}",
        current.unwrap_or("-"),
        tunable.default,
        tunable
            .range
            .map_or(String::new(), |range| format!(" swaptop accepts {range}."))
    )];
    numbers.push(match persisted {
        Some(persisted) => format!(
            "Persisted {} in {}: the value the next boot sets.",
            persisted.value,
            persisted.origin_label()
        ),
        None => {
            "Persisted -: nothing sets it at boot, so a reboot goes back to the kernel default."
                .to_string()
        }
    });

    let mut terms = Vec::new();
    if is_sysctl {
        terms.push(format!(
            "Changing it here applies at once and is lost at reboot. s saves the live value to {SWAPTOP_CONF}, which systemd-sysctl reads at boot, unless a later file in sysctl.d overrides it."
        ));
    } else {
        terms.push("zswap settings are module parameters. They persist only on the kernel command line, so swaptop shows them read-only.".to_string());
    }
    terms.push("Default is what the kernel uses when nothing sets the value; \"config\" means it depends on how the kernel was built.".to_string());

    let actions = if is_sysctl {
        vec![if state.is_root {
            "Enter changes it, s saves the live value for boot, u restores what it was when swaptop started.".to_string()
        } else {
            "Run swaptop as root (sudo swaptop) to change it. Enter then changes it, s saves it for boot and u restores the old values.".to_string()
        }]
    } else {
        vec![format!(
            "Add {}=<value> to the kernel command line in the bootloader configuration and reboot.",
            tunable.name
        )]
    };

    let location = match tunable.source {
        TunableSource::Sysctl => format!("/proc/sys/{}", tunable.relative_path()),
        TunableSource::Zswap => format!("/sys/module/zswap/parameters/{}", tunable.relative_path()),
    };
    Explanation {
        title: tunable.name.to_string(),
        summary: vec![summary.to_string()],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                if note.is_empty() {
                    vec![]
                } else {
                    vec![note.to_string()]
                },
            ),
            Section::new(HOW_IT_ADDS_UP, numbers),
            Section::new(
                RIGHT_NOW,
                vec![format!(
                    "Live {}, default {}, saved for boot {}.",
                    current.unwrap_or("-"),
                    tunable.default,
                    persisted.map_or("nowhere".to_string(), |persisted| format!(
                        "{} ({})",
                        persisted.value,
                        persisted.origin_label()
                    ))
                )],
            ),
            Section::new(CONFUSING_TERMS, terms),
            Section::new(WHAT_TO_DO, actions),
            Section::new(
                SOURCES,
                vec![
                    format!("Current: {location}."),
                    if is_sysctl {
                        "Persisted: the .conf files of /etc/sysctl.d, /run/sysctl.d, /usr/local/lib/sysctl.d and /usr/lib/sysctl.d, resolved the way systemd-sysctl does.".to_string()
                    } else {
                        "Persisted: the kernel command line in /proc/cmdline.".to_string()
                    },
                ],
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_helpers::make_zram_tuning_state;

    #[test]
    fn a_suggestion_is_the_assessment_of_its_setting() {
        let explanation = explain_tunable(&make_zram_tuning_state(), TunableId::Swappiness);

        assert_eq!(
            explanation.assessment,
            Assessment::new(
                PressureLevel::Watch,
                "Suggested 180: vm.swappiness is 15 with zram only. Source: kernel \
                 admin-guide/sysctl/vm.rst; 180 is the Pop!_OS zram default (pop-default-settings)."
            )
        );
    }
}
