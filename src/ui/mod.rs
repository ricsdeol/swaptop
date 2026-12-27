pub(crate) mod create_swap;
mod create_swap_hints;
mod design;
mod devices;
mod explain;
mod health;
mod help_overlay;
mod overview;
pub(crate) mod process_detail;
mod processes;
mod statusbar;
mod tuning;

use std::rc::Rc;

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    prelude::Rect,
    text::{Line, Span},
    widgets::{Block, Borders, Tabs},
};

use crate::app::{AppState, Overlay, Tab};

fn screen_layout(area: Rect, state: &AppState) -> Rc<[Rect]> {
    let room = area
        .height
        .saturating_sub(TAB_BAR_HEIGHT + 2 * design::OUTER_GAP);
    build_layout(area, statusbar::height(state, area.width, room))
}

/// Whether the Overview has the rows to show the Pressure and Activity panels, so the focus
/// does not rest on one the user cannot see.
pub fn overview_metrics_visible(area: Rect, state: &AppState) -> bool {
    overview::shows_metrics(screen_layout(area, state)[1].height)
}

/// Like `overview_metrics_visible`, for the swap setup block of the Tuning tab.
pub fn tuning_setup_visible(area: Rect, state: &AppState) -> bool {
    tuning::shows_setup(screen_layout(area, state)[1].height, state)
}

pub fn render(frame: &mut Frame, state: &AppState) {
    let layout = screen_layout(frame.area(), state);

    render_tabbar(frame, layout[0], state);

    match state.active_tab {
        Tab::Overview => overview::render(frame, layout[1], state),
        Tab::Processes => processes::render(frame, layout[1], state),
        Tab::Devices => devices::render(frame, layout[1], state),
        Tab::Tuning => tuning::render(frame, layout[1], state),
    }

    statusbar::render(frame, layout[2], state);

    render_overlay(frame, layout[1], state);
}

/// Device and wizard modals are centred on the content area, the process detail, the help and
/// the explanations on the frame.
fn render_overlay(frame: &mut Frame, content_area: Rect, state: &AppState) {
    match &state.overlay {
        Overlay::None | Overlay::Filter | Overlay::TuningEdit(_) => {}
        Overlay::ConfirmDeviceOp(pending) => {
            devices::render_confirm(frame, content_area, pending, state);
        }
        Overlay::ConfirmOffDelete(confirm) => {
            devices::render_off_delete_confirm(frame, content_area, confirm);
        }
        Overlay::CreateSwap(modal) => create_swap::render(frame, content_area, modal, state),
        Overlay::ProcessDetail { pid, confirm_kill } => {
            process_detail::render(frame, state, *pid, *confirm_kill);
        }
        Overlay::Help { scroll } => help_overlay::render(frame, state.active_tab, *scroll),
        Overlay::Explain { target, scroll } => explain::render(frame, state, target, *scroll),
    }
}

pub(super) const TAB_BAR_HEIGHT: u16 = 3;

fn build_layout(area: Rect, status_height: u16) -> Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(TAB_BAR_HEIGHT), // [0] tab bar
            Constraint::Min(0),                 // [1] content
            Constraint::Length(status_height),  // [2] status bar
        ])
        .spacing(design::OUTER_GAP)
        .split(area)
}

fn render_tabbar(frame: &mut Frame, area: Rect, state: &AppState) {
    let titles = vec![
        Line::from(vec![
            Span::styled("1", design::tab_index()),
            Span::styled(":Overview", design::body()),
        ]),
        Line::from(vec![
            Span::styled("2", design::tab_index()),
            Span::styled(":Processes", design::body()),
        ]),
        Line::from(vec![
            Span::styled("3", design::tab_index()),
            Span::styled(":Devices", design::body()),
        ]),
        Line::from(vec![
            Span::styled("4", design::tab_index()),
            Span::styled(":Tuning", design::body()),
        ]),
    ];

    let selected = match state.active_tab {
        Tab::Overview => 0,
        Tab::Processes => 1,
        Tab::Devices => 2,
        Tab::Tuning => 3,
    };

    let mut block = Block::default()
        .title(Span::styled(" swaptop ", design::accent()))
        .borders(Borders::ALL)
        .border_style(design::border_focus());
    if let Some(badge) = health::badge(state, area.width) {
        block = block.title(badge);
    }

    let tabs = Tabs::new(titles)
        .block(block)
        .select(selected)
        .style(design::dim())
        .highlight_style(design::tab_selected())
        .divider(Span::styled(" │ ", design::dim()));

    frame.render_widget(tabs, area);
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::actions::Action;
    use crate::actions::{DeviceOpKind, DeviceOpRequest};
    use crate::app::test_helpers::{
        make_caps, make_device, make_process, make_snapshot, make_tuning_snapshot,
        make_zram_tuning_state,
    };
    use crate::app::{ConfirmOffDelete, ExplainTarget, OverviewPanel};
    use crate::create_swap::{
        CreateSwapField, CreateSwapModal, CreateSwapMode, CreateSwapStep, PathCompletions,
    };
    use crate::platform::{
        CompressedSwap, CreateSwapPlan, CreateSwapRequest, KernelMemoryStats, MemoryPressure,
        PressureAverages, StepId, StepStatus, SwapDevice, SwapKind, SwapPriority, VmCounters,
        ZswapStatus,
    };
    use ratatui::style::{Color, Modifier};
    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, layout::Position};
    use rstest::rstest;

    #[derive(Debug, Clone, Copy)]
    enum Scenario {
        NoOverlay,
        Filter,
        ConfirmDeviceOp,
        ConfirmOffDelete,
        ConfirmOffDeleteWithFstabLine,
        ConfirmAddToFstab,
        ConfirmRemoveFromFstab,
        CreateSwapForm,
        CreateSwapFormWithCompletions,
        CreateSwapProgressWithError,
        CreateSwapActivateOnly,
        ProcessDetail,
        ProcessDetailConfirmingKill,
        TuningEdit,
        Help,
        HelpScrolledToTheEnd,
        ExplainProcess,
        ExplainEndedProcess,
        ExplainDevice,
        ExplainGoneDevice,
        ExplainRam,
        ExplainSwap,
        ExplainVerdict,
        ExplainPressure,
        ExplainActivity,
        ExplainTunable,
        ExplainSwapSetup,
    }

    fn request() -> CreateSwapRequest {
        CreateSwapRequest {
            path: "/swapfile".into(),
            size_bytes: 2 * 1024 * 1024 * 1024,
            priority: SwapPriority::try_from(-1).unwrap(),
            plan: CreateSwapPlan::Full {
                activate_after: true,
            },
        }
    }

    fn overlay_for(scenario: Scenario) -> Overlay {
        let create_swap = |mode: CreateSwapMode| {
            Overlay::CreateSwap(Box::new(CreateSwapModal {
                mode,
                ..CreateSwapModal::default()
            }))
        };
        match scenario {
            Scenario::NoOverlay => Overlay::None,
            Scenario::Filter => Overlay::Filter,
            Scenario::ConfirmDeviceOp => Overlay::ConfirmDeviceOp(DeviceOpRequest {
                path: "/dev/sda2".into(),
                kind: DeviceOpKind::Off,
                priority: Some(-1),
            }),
            Scenario::ConfirmOffDelete => Overlay::ConfirmOffDelete(ConfirmOffDelete {
                path: "/swapfile".into(),
                delete_file: true,
                active: true,
                fstab_line: None,
                remove_fstab_line: false,
            }),
            Scenario::ConfirmOffDeleteWithFstabLine => {
                Overlay::ConfirmOffDelete(ConfirmOffDelete {
                    path: "/swapfile".into(),
                    delete_file: true,
                    active: true,
                    fstab_line: Some("/swapfile none swap sw 0 0".into()),
                    remove_fstab_line: true,
                })
            }
            Scenario::ConfirmAddToFstab => Overlay::ConfirmDeviceOp(DeviceOpRequest {
                path: "/swapfile".into(),
                kind: DeviceOpKind::AddToFstab,
                priority: Some(0),
            }),
            Scenario::ConfirmRemoveFromFstab => Overlay::ConfirmDeviceOp(DeviceOpRequest {
                path: "/swapfile".into(),
                kind: DeviceOpKind::RemoveFromFstab,
                priority: None,
            }),
            Scenario::CreateSwapForm => create_swap(CreateSwapMode::Form {
                focused_field: CreateSwapField::Path,
            }),
            Scenario::CreateSwapFormWithCompletions => {
                Overlay::CreateSwap(Box::new(CreateSwapModal {
                    completions: PathCompletions {
                        items: vec!["/swapfile".to_string(), "/swap.img".to_string()],
                        selected: Some(0),
                    },
                    ..CreateSwapModal::default()
                }))
            }
            Scenario::CreateSwapProgressWithError => create_swap(CreateSwapMode::Progress {
                steps: StepId::ALL
                    .into_iter()
                    .map(|id| CreateSwapStep {
                        id,
                        status: StepStatus::Error("boom".to_string()),
                    })
                    .collect(),
                request: request(),
            }),
            Scenario::CreateSwapActivateOnly => create_swap(CreateSwapMode::ConfirmActivateOnly {
                path: "/swapfile".into(),
                size_bytes: 4096,
                priority: SwapPriority::try_from(-1).unwrap(),
            }),
            Scenario::ProcessDetail => Overlay::ProcessDetail {
                pid: 42,
                confirm_kill: false,
            },
            Scenario::ProcessDetailConfirmingKill => Overlay::ProcessDetail {
                pid: 42,
                confirm_kill: true,
            },
            Scenario::TuningEdit => Overlay::TuningEdit("60".to_string()),
            Scenario::Help => Overlay::Help { scroll: 0 },
            Scenario::HelpScrolledToTheEnd => Overlay::Help {
                scroll: crate::help::line_count(Tab::Overview) - 1,
            },
            Scenario::ExplainProcess => Overlay::Explain {
                target: ExplainTarget::Process { pid: 42 },
                scroll: 0,
            },
            Scenario::ExplainEndedProcess => Overlay::Explain {
                target: ExplainTarget::Process { pid: 9999 },
                scroll: 0,
            },
            Scenario::ExplainDevice => Overlay::Explain {
                target: ExplainTarget::Device {
                    path: "/dev/sda2".into(),
                },
                scroll: 0,
            },
            Scenario::ExplainGoneDevice => Overlay::Explain {
                target: ExplainTarget::Device {
                    path: "/dev/gone".into(),
                },
                scroll: 0,
            },
            Scenario::ExplainRam => Overlay::Explain {
                target: ExplainTarget::Panel(OverviewPanel::Ram),
                scroll: 0,
            },
            Scenario::ExplainSwap => Overlay::Explain {
                target: ExplainTarget::Panel(OverviewPanel::Swap),
                scroll: 0,
            },
            Scenario::ExplainVerdict => Overlay::Explain {
                target: ExplainTarget::Panel(OverviewPanel::Verdict),
                scroll: 0,
            },
            Scenario::ExplainPressure => Overlay::Explain {
                target: ExplainTarget::Panel(OverviewPanel::Pressure),
                scroll: 0,
            },
            Scenario::ExplainSwapSetup => Overlay::Explain {
                target: ExplainTarget::SwapSetup,
                scroll: 0,
            },
            Scenario::ExplainTunable => Overlay::Explain {
                target: ExplainTarget::Tunable(crate::platform::TunableId::Swappiness),
                scroll: 0,
            },
            Scenario::ExplainActivity => Overlay::Explain {
                target: ExplainTarget::Panel(OverviewPanel::Activity),
                scroll: 0,
            },
        }
    }

    fn state_on(tab: Tab, scenario: Scenario) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        snapshot.processes = vec![
            make_process(42, "firefox", 1024),
            make_process(7, "bash", 0),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot.clone()));
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::TuningLoaded(make_tuning_snapshot()));
        state.active_tab = tab;
        state.overlay = overlay_for(scenario);
        state
    }

    fn draw(state: &AppState, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render(frame, state)).unwrap();
        terminal
    }

    fn buffer_text(buffer: &Buffer) -> String {
        let area = buffer.area;
        (area.top()..area.bottom())
            .map(|row| {
                (area.left()..area.right())
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[rstest]
    fn render_does_not_panic(
        #[values(Tab::Overview, Tab::Processes, Tab::Devices, Tab::Tuning)] tab: Tab,
        #[values(
            Scenario::NoOverlay,
            Scenario::Filter,
            Scenario::ConfirmDeviceOp,
            Scenario::ConfirmOffDelete,
            Scenario::ConfirmOffDeleteWithFstabLine,
            Scenario::ConfirmAddToFstab,
            Scenario::ConfirmRemoveFromFstab,
            Scenario::CreateSwapForm,
            Scenario::CreateSwapFormWithCompletions,
            Scenario::CreateSwapProgressWithError,
            Scenario::CreateSwapActivateOnly,
            Scenario::ProcessDetail,
            Scenario::ProcessDetailConfirmingKill,
            Scenario::TuningEdit,
            Scenario::Help,
            Scenario::HelpScrolledToTheEnd,
            Scenario::ExplainProcess,
            Scenario::ExplainEndedProcess,
            Scenario::ExplainDevice,
            Scenario::ExplainGoneDevice,
            Scenario::ExplainRam,
            Scenario::ExplainSwap,
            Scenario::ExplainVerdict,
            Scenario::ExplainPressure,
            Scenario::ExplainActivity,
            Scenario::ExplainTunable,
            Scenario::ExplainSwapSetup
        )]
        scenario: Scenario,
        #[values((120, 40), (80, 24), (40, 8), (1, 1))] size: (u16, u16),
    ) {
        let state = state_on(tab, scenario);
        draw(&state, size.0, size.1);
    }

    /// Two snapshots a second apart so every process seen twice has a swap rate; pid 9 only
    /// shows up in the second one and has none.
    fn state_with_swap_rates(group_presses: usize, expand_first_group: bool) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut chrome = make_process(10, "chrome", 400);
        chrome.exe_path = Some("/opt/google/chrome/chrome".into());
        chrome.cgroup = Some("/user.slice/app-chrome-1.scope".into());
        let mut insync = make_process(11, "insync", 388);
        insync.exe_path = Some("/usr/lib/insync/insync".into());
        let mut first = make_snapshot();
        first.processes = vec![
            chrome.clone(),
            make_process(12, "chrome", 100),
            insync.clone(),
        ];
        let mut second = make_snapshot();
        second.timestamp = first.timestamp + std::time::Duration::from_secs(1);
        chrome.swap = 400 + 3 * 1024 * 1024;
        insync.swap = 100;
        second.processes = vec![
            chrome,
            make_process(12, "chrome", 100),
            insync,
            make_process(9, "bash", 0),
        ];
        state.handle_action(Action::UpdateSnapshot(first));
        state.handle_action(Action::UpdateSnapshot(second));
        state.active_tab = Tab::Processes;
        for _ in 0..group_presses {
            state.handle_action(Action::CycleProcessGrouping);
        }
        if expand_first_group {
            state.handle_action(Action::ExpandSelectedGroup);
        }
        state
    }

    #[rstest]
    fn grouped_tables_render_at_every_size(
        #[values(0, 1, 2, 3)] group_presses: usize,
        #[values(false, true)] expand_first_group: bool,
        #[values((120, 40), (80, 24), (40, 8), (1, 1))] size: (u16, u16),
    ) {
        let state = state_with_swap_rates(group_presses, expand_first_group);
        draw(&state, size.0, size.1);
    }

    #[test]
    fn the_swap_rate_column_shows_signed_rates_and_a_dash_without_two_samples() {
        let state = state_with_swap_rates(0, false);

        let lines = text_lines(&state, 120, 40);

        assert!(
            lines.iter().any(|line| line.contains("Swap Δ")),
            "{lines:?}"
        );
        let (_, chrome) = line_with(&lines, "10 chrome");
        assert!(chrome.contains("+3 MiB/s"), "{chrome}");
        let (_, insync) = line_with(&lines, "11 insync");
        assert!(insync.contains("-288 B/s"), "{insync}");
        let (_, bash) = line_with(&lines, " 9 bash");
        assert!(bash.contains(" - "), "{bash}");
    }

    #[test]
    fn grouping_by_app_sums_members_and_expands_on_demand() {
        let collapsed = text_lines(&state_with_swap_rates(1, false), 120, 40);
        let (_, chrome_group) = line_with(&collapsed, "▶ chrome");
        assert!(chrome_group.contains(" 2 "), "{chrome_group}");
        let (_, summary) = line_with(&collapsed, "processes in");
        assert!(summary.contains("4 processes in 3 groups"), "{summary}");
        assert!(summary.contains("swapping out: chrome"), "{summary}");
        assert!(collapsed.iter().all(|line| !line.contains("/opt/google")));

        let expanded = text_lines(&state_with_swap_rates(1, true), 120, 40);
        line_with(&expanded, "▼ chrome");
        let (_, member) = line_with(&expanded, "/opt/google/chrome/chrome");
        assert!(member.contains("10  chrome"), "{member}");
    }

    #[test]
    fn grouping_by_cgroup_names_groups_after_the_unit() {
        let lines = text_lines(&state_with_swap_rates(3, false), 120, 40);

        line_with(&lines, "group: cgroup");
        line_with(&lines, "▶ app-chrome-1.scope");
        line_with(&lines, "▶ (unknown)");
    }

    #[test]
    fn a_group_row_keeps_the_name_strong_when_selected() {
        let state = state_with_swap_rates(1, false);

        let terminal = draw(&state, 120, 40);

        let (foreground, background, _) = style_of(terminal.backend().buffer(), "▶ chrome");
        assert_eq!((foreground, background), (Color::White, Color::DarkGray));
    }

    fn style_of(buffer: &Buffer, needle: &str) -> (Color, Color, Modifier) {
        let area = buffer.area;
        for row in area.top()..area.bottom() {
            let symbols: Vec<&str> = (area.left()..area.right())
                .map(|column| buffer[(column, row)].symbol())
                .collect();
            let needle_symbols: Vec<String> = needle.chars().map(String::from).collect();
            if let Some(start) = symbols.windows(needle_symbols.len()).position(|window| {
                window
                    .iter()
                    .zip(&needle_symbols)
                    .all(|(cell, wanted)| cell == wanted)
            }) {
                let cell = &buffer[(area.left() + u16::try_from(start).unwrap(), row)];
                return (cell.fg, cell.bg, cell.modifier);
            }
        }
        panic!("{needle:?} is not on screen:\n{}", buffer_text(buffer));
    }

    const KEY_HINT: (Color, Color, Modifier) = (Color::Black, Color::Cyan, Modifier::BOLD);
    const DIM: (Color, Color, Modifier) = (Color::DarkGray, Color::Reset, Modifier::empty());
    const STRONG: (Color, Color, Modifier) = (Color::White, Color::Reset, Modifier::BOLD);

    #[rstest]
    #[case::statusbar_key(Tab::Overview, Scenario::NoOverlay, " q ", KEY_HINT)]
    #[case::statusbar_description(Tab::Overview, Scenario::NoOverlay, "quit", DIM)]
    #[case::processes_key(Tab::Processes, Scenario::NoOverlay, " j/k ", KEY_HINT)]
    #[case::processes_description(Tab::Processes, Scenario::NoOverlay, " navigate", DIM)]
    #[case::processes_header(Tab::Processes, Scenario::NoOverlay, "PID", (Color::Cyan, Color::Reset, Modifier::BOLD))]
    #[case::processes_selected_row(Tab::Processes, Scenario::NoOverlay, "firefox", (Color::White, Color::DarkGray, Modifier::BOLD))]
    #[case::devices_key(Tab::Devices, Scenario::NoOverlay, " j/k ", KEY_HINT)]
    #[case::devices_description(Tab::Devices, Scenario::NoOverlay, " on/off", DIM)]
    #[case::devices_column_header(Tab::Devices, Scenario::NoOverlay, "Path", (Color::DarkGray, Color::Reset, Modifier::BOLD))]
    #[case::overview_label(Tab::Overview, Scenario::NoOverlay, "Devices active: ", DIM)]
    #[case::overview_value(Tab::Overview, Scenario::NoOverlay, "Memory History", STRONG)]
    #[case::ram_gauge_at_half(Tab::Overview, Scenario::NoOverlay, " RAM ", (Color::Black, Color::Green, Modifier::BOLD))]
    #[case::tab_number(Tab::Overview, Scenario::NoOverlay, "2:", (Color::Yellow, Color::Reset, Modifier::BOLD))]
    #[case::create_swap_title(Tab::Devices, Scenario::CreateSwapForm, " New Swap File ", (Color::Cyan, Color::Reset, Modifier::BOLD))]
    #[case::device_confirm_key(Tab::Devices, Scenario::ConfirmDeviceOp, " c ", KEY_HINT)]
    #[case::tuning_key(Tab::Tuning, Scenario::NoOverlay, " Enter ", KEY_HINT)]
    #[case::tuning_header(Tab::Tuning, Scenario::NoOverlay, "Setting", (Color::DarkGray, Color::Reset, Modifier::BOLD))]
    #[case::tuning_selected_row(Tab::Tuning, Scenario::NoOverlay, "vm.swappiness", (Color::Reset, Color::DarkGray, Modifier::BOLD | Modifier::REVERSED))]
    #[case::tuning_current_value(Tab::Tuning, Scenario::NoOverlay, "125", STRONG)]
    #[case::tuning_default_that_depends_on_the_machine(
        Tab::Tuning,
        Scenario::NoOverlay,
        "auto",
        DIM
    )]
    #[case::tuning_title(Tab::Tuning, Scenario::NoOverlay, " Kernel memory settings ", STRONG)]
    #[case::tuning_tab_number(Tab::Overview, Scenario::NoOverlay, "4:", (Color::Yellow, Color::Reset, Modifier::BOLD))]
    fn key_cells_keep_their_style(
        #[case] tab: Tab,
        #[case] scenario: Scenario,
        #[case] needle: &str,
        #[case] expected: (Color, Color, Modifier),
    ) {
        let state = state_on(tab, scenario);

        let terminal = draw(&state, 120, 40);

        assert_eq!(style_of(terminal.backend().buffer(), needle), expected);
    }

    #[test]
    fn device_confirmation_shows_the_operation_and_the_device() {
        let state = state_on(Tab::Devices, Scenario::ConfirmDeviceOp);

        let terminal = draw(&state, 120, 40);

        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Deactivate /dev/sda2?"), "{text}");
        assert!(text.contains(" Confirm "), "{text}");
    }

    fn text_lines(state: &AppState, width: u16, height: u16) -> Vec<String> {
        let terminal = draw(state, width, height);
        buffer_text(terminal.backend().buffer())
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn line_with<'a>(lines: &'a [String], needle: &str) -> (usize, &'a str) {
        lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.contains(needle))
            .map(|(row, line)| (row, line.as_str()))
            .unwrap_or_else(|| panic!("{needle:?} is not on screen:\n{}", lines.join("\n")))
    }

    #[test]
    fn devices_column_header_sits_inside_the_swap_devices_block() {
        let state = state_on(Tab::Devices, Scenario::NoOverlay);

        let lines = text_lines(&state, 120, 40);

        let (title_row, _) = line_with(&lines, "Swap Devices");
        let (header_row, header) = line_with(&lines, "Path");
        assert_eq!(header_row, title_row + 1, "{}", lines.join("\n"));
        assert!(header.starts_with('│') && header.trim_end().ends_with('│'));
    }

    #[test]
    fn overview_chart_legend_is_only_in_the_block_title() {
        let state = state_on(Tab::Overview, Scenario::NoOverlay);

        let lines = text_lines(&state, 120, 40);

        let (title_row, title) = line_with(&lines, "Memory History");
        assert!(
            title.contains("━━ RAM") && title.contains("━━ Swap"),
            "{title}"
        );
        let (summary_row, _) = line_with(&lines, "Devices active");
        for line in &lines[title_row + 1..summary_row] {
            assert!(!line.contains("RAM") && !line.contains("Swap"), "{line}");
        }
    }

    #[test]
    fn overview_shows_the_collecting_note_until_the_window_fills() {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);

        let collecting = text_lines(&state, 120, 40).join("\n");
        assert!(
            collecting.contains("collecting… (0s of 120s)"),
            "{collecting}"
        );

        state.start_time -= std::time::Duration::from_secs(120);
        let full = text_lines(&state, 120, 40).join("\n");
        assert!(!full.contains("collecting"), "{full}");
    }

    const PSI_SOME_HIGH: (f64, f64) = (18.4, 6.1);

    /// Four snapshots, one second apart, with 1.2k pages/s swapped in.
    fn state_with_health(tab: Tab, pressure: Option<(f64, f64)>) -> AppState {
        state_with_health_and_processes(tab, pressure, |_| vec![])
    }

    fn state_with_health_and_processes(
        tab: Tab,
        pressure: Option<(f64, f64)>,
        processes_at: impl Fn(u64) -> Vec<crate::platform::ProcessRow>,
    ) -> AppState {
        let mut state = state_on(tab, Scenario::NoOverlay);
        let averages = |avg10| PressureAverages {
            avg10,
            avg60: avg10 / 2.0,
            avg300: avg10 / 4.0,
        };
        for second in 0..4_u64 {
            let mut snapshot = make_snapshot();
            snapshot.timestamp = state.start_time + std::time::Duration::from_secs(second);
            snapshot.processes = processes_at(second);
            snapshot.kernel = KernelMemoryStats {
                available: Some(14 * 1024 * 1024 * 1024),
                pressure: pressure.map(|(some, full)| MemoryPressure {
                    some: averages(some),
                    full: averages(full),
                }),
                counters: Some(VmCounters {
                    swap_in: second * 1200,
                    swap_out: second * 340,
                    major_faults: second * 410,
                }),
                page_size: 4096,
            };
            state.handle_action(Action::UpdateSnapshot(snapshot));
        }
        state
    }

    #[rstest]
    fn render_does_not_panic_with_pressure_data(
        #[values(Tab::Overview, Tab::Processes, Tab::Devices)] tab: Tab,
        #[values(None, Some(PSI_SOME_HIGH))] pressure: Option<(f64, f64)>,
        #[values((120, 40), (80, 24), (80, 18), (40, 8), (20, 3), (1, 1))] size: (u16, u16),
    ) {
        let state = state_with_health(tab, pressure);
        draw(&state, size.0, size.1);
    }

    #[test]
    fn overview_shows_the_pressure_and_activity_boxes_and_the_verdict() {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 120, 40);

        let (_, psi_title) = line_with(&lines, "Pressure (PSI): % of time waiting for memory");
        assert!(psi_title.contains("Swap activity"), "{psi_title}");
        let (_, some_row) = line_with(&lines, "some task");
        assert!(
            some_row.contains("18.4% watch")
                && some_row.contains("60s 9.2%")
                && some_row.contains("5m 4.6%"),
            "{some_row}"
        );
        assert!(
            some_row.contains("in") && some_row.contains("1.2k pg/s"),
            "{some_row}"
        );
        let (_, full_row) = line_with(&lines, "all tasks");
        assert!(
            full_row.contains("6.1% high") && full_row.contains("340 pg/s"),
            "{full_row}"
        );
        assert!(line_with(&lines, "major faults").1.contains("410 /s"));
        let (verdict_row, _) = line_with(&lines, "Verdict");
        assert!(
            lines[verdict_row + 1].contains("Memory is short. Apps are waiting on swap."),
            "{}",
            lines.join("\n")
        );
    }

    #[test]
    fn a_narrow_pressure_box_keeps_the_labels_and_drops_the_five_minute_average() {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 80, 40);

        assert!(
            line_with(&lines, "Pressure (PSI)")
                .1
                .contains("Swap activity")
        );
        let (_, some_row) = line_with(&lines, "some task");
        assert!(
            some_row.contains("18.4% watch")
                && some_row.contains("60s 9.2%")
                && !some_row.contains("5m "),
            "{some_row}"
        );
    }

    #[test]
    fn a_pressure_box_with_no_room_for_the_minute_average_leaves_it_out() {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 60, 40);

        let (_, some_row) = line_with(&lines, "some task");
        assert!(
            some_row.contains("18.4% watch") && !some_row.contains("60s"),
            "{some_row}"
        );
    }

    #[test]
    fn overview_says_when_psi_is_unavailable_and_keeps_the_swap_activity() {
        let state = state_with_health(Tab::Overview, None);

        let lines = text_lines(&state, 120, 40);

        assert!(line_with(&lines, "PSI unavailable").1.contains("1.2k pg/s"));
        assert!(line_with(&lines, "CONFIG_PSI").1.contains("340 pg/s"));
        assert!(line_with(&lines, "Swap is active").1.contains('▲'));
    }

    #[test]
    fn ram_gauge_shows_the_available_memory() {
        let state = state_with_health(Tab::Overview, None);

        let lines = text_lines(&state, 120, 40);

        assert!(line_with(&lines, "RAM ").1.contains("avail 14 GiB"));
    }

    #[test]
    fn ram_gauge_drops_avail_before_it_would_push_the_percentage_out() {
        let state = state_with_health(Tab::Overview, None);

        let lines = text_lines(&state, 40, 24);

        let (_, ram_row) = line_with(&lines, "RAM ");
        assert!(
            ram_row.contains("(50%)") && !ram_row.contains("avail"),
            "{ram_row}"
        );
    }

    #[test]
    fn ram_gauge_omits_avail_when_the_kernel_does_not_report_it() {
        let state = state_on(Tab::Overview, Scenario::NoOverlay);

        let lines = text_lines(&state, 120, 40);

        assert!(!line_with(&lines, "RAM ").1.contains("avail"));
    }

    #[test]
    fn at_80x24_the_boxes_collapse_into_one_line_under_the_verdict() {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 80, 24);

        let (verdict_row, _) = line_with(&lines, "Memory is short");
        assert!(
            lines[verdict_row + 1].contains("PSI some 18.4%  full 6.1%"),
            "{}",
            lines.join("\n")
        );
        assert!(lines[verdict_row + 1].contains("swap in 1.2k  out 340 pg/s"));
        let text = lines.join("\n");
        assert!(
            !text.contains("Pressure (PSI)") && text.contains("Memory History"),
            "{text}"
        );
    }

    const MIB: u64 = 1024 * 1024;

    fn state_with_a_swap_out(tab: Tab, pressure: Option<(f64, f64)>) -> AppState {
        state_with_health_and_processes(tab, pressure, |second| {
            vec![
                make_process(11, "insync", 100 * MIB + 12 * MIB * second),
                make_process(12, "chrome", 400 * MIB + MIB * second),
                make_process(13, "bash", 0),
            ]
        })
    }

    const SWAP_OUT_LINE: &str = "Biggest swap-out: insync (+12 MiB/s).";

    #[test]
    fn the_verdict_box_names_the_biggest_swap_out_under_the_verdict() {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 120, 40);

        let (verdict_row, verdict) = line_with(&lines, "Memory is short");
        let swap_out = &lines[verdict_row + 1];
        assert!(
            swap_out.contains(
                "Biggest swap-out: insync (+12 MiB/s). Press 2 for processes, i to explain."
            ),
            "{}",
            lines.join("\n")
        );
        let column_of = |line: &str, word: &str| line[..line.find(word).unwrap()].chars().count();
        assert_eq!(
            column_of(swap_out, "Biggest"),
            column_of(verdict, "Memory"),
            "the line lines up with the verdict text"
        );
        assert!(
            lines[verdict_row + 2].starts_with('└'),
            "{}",
            lines.join("\n")
        );
    }

    #[test]
    fn the_collapsed_overview_keeps_the_swap_out_between_the_verdict_and_the_metrics() {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, 80, 24);

        let (verdict_row, _) = line_with(&lines, "Memory is short");
        assert!(
            lines[verdict_row + 1].contains(SWAP_OUT_LINE),
            "{}",
            lines.join("\n")
        );
        assert!(
            lines[verdict_row + 2].contains("PSI some"),
            "{}",
            lines.join("\n")
        );
    }

    #[rstest]
    #[case::no_pressure_and_flat_swap(None)]
    #[case::pressure(Some(PSI_SOME_HIGH))]
    fn no_line_without_a_growing_swap(#[case] pressure: Option<(f64, f64)>) {
        let state = state_with_health_and_processes(Tab::Overview, pressure, |_| {
            vec![make_process(11, "insync", 100 * MIB)]
        });

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("Biggest swap-out"), "{text}");
    }

    #[test]
    fn no_line_while_memory_is_calm_even_with_processes_growing() {
        let mut state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));
        state.verdict = Some(crate::app::Verdict {
            level: crate::app::verdict::PressureLevel::Ok,
            kind: crate::app::verdict::VerdictKind::NoSwapInUse,
        });

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("Biggest swap-out"), "{text}");
    }

    #[rstest]
    #[case::full_density_with_a_spare_row(120, 40, true)]
    #[case::compact_density_with_a_spare_row(80, 24, true)]
    #[case::compact_without_a_spare_row(80, 23, false)]
    #[case::minimal(40, 8, false)]
    fn the_swap_out_line_is_the_first_thing_to_go(
        #[case] width: u16,
        #[case] height: u16,
        #[case] shown: bool,
    ) {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        let text = text_lines(&state, width, height).join("\n");

        assert_eq!(text.contains("Biggest swap-out"), shown, "{text}");
    }

    #[test]
    fn the_swap_out_line_shows_at_every_height_from_the_compact_layout_up() {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        for height in 24..=44 {
            let text = text_lines(&state, 100, height).join("\n");
            assert!(text.contains(SWAP_OUT_LINE), "height {height}:\n{text}");
            assert!(text.contains("Memory History"), "height {height}:\n{text}");
        }
    }

    #[rstest]
    #[case::box_fits_the_hints(79, true)]
    #[case::box_one_column_short(78, false)]
    fn the_box_counts_its_border_when_fitting_the_swap_out_hints(
        #[case] width: u16,
        #[case] hints_shown: bool,
    ) {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        let text = text_lines(&state, width, 40).join("\n");

        assert!(text.contains(SWAP_OUT_LINE), "{text}");
        assert_eq!(
            text.contains("Press 2 for processes"),
            hints_shown,
            "{text}"
        );
    }

    #[test]
    fn the_swap_out_line_loses_its_hints_on_a_narrow_overview() {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));

        let text = text_lines(&state, 60, 24).join("\n");

        assert!(text.contains(SWAP_OUT_LINE), "{text}");
        assert!(!text.contains("Press 2"), "{text}");
    }

    #[rstest]
    fn render_does_not_panic_with_a_swap_out_line(
        #[values((120, 40), (80, 24), (80, 19), (60, 17), (40, 8), (20, 3), (1, 1))] size: (
            u16,
            u16,
        ),
    ) {
        let state = state_with_a_swap_out(Tab::Overview, Some(PSI_SOME_HIGH));
        draw(&state, size.0, size.1);
    }

    #[test]
    fn collapsed_line_says_psi_is_unavailable() {
        let state = state_with_health(Tab::Overview, None);

        let lines = text_lines(&state, 80, 24);

        assert!(line_with(&lines, "PSI unavailable").1.contains("swap in"));
    }

    #[rstest]
    #[case::wide(120, "● pressure: high")]
    #[case::narrow(40, "● high")]
    fn the_tab_bar_badge_follows_the_verdict_level(#[case] width: u16, #[case] badge: &str) {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let lines = text_lines(&state, width, 8);

        let (row, line) = line_with(&lines, badge);
        assert_eq!(row, 0, "the badge sits on the tab bar's top border");
        assert!(line.contains("swaptop"), "{line}");
    }

    #[rstest]
    #[case::processes(Tab::Processes)]
    #[case::devices(Tab::Devices)]
    fn the_badge_is_visible_on_every_tab(#[case] tab: Tab) {
        let state = state_with_health(tab, Some(PSI_SOME_HIGH));

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("● pressure: high"), "{text}");
    }

    #[rstest]
    #[case::ok(None, "● pressure: ok", Color::Green)]
    #[case::watch(Some((6.0, 0.0)), "● pressure: watch", Color::Yellow)]
    #[case::high(Some(PSI_SOME_HIGH), "● pressure: high", Color::Red)]
    fn the_badge_colour_follows_the_level(
        #[case] pressure: Option<(f64, f64)>,
        #[case] badge: &str,
        #[case] expected_colour: Color,
    ) {
        let mut state = state_with_health(Tab::Overview, pressure);
        if pressure.is_none() {
            state.verdict = Some(crate::app::Verdict {
                level: crate::app::verdict::PressureLevel::Ok,
                kind: crate::app::verdict::VerdictKind::NoSwapInUse,
            });
        }

        let terminal = draw(&state, 120, 40);

        assert_eq!(
            style_of(terminal.backend().buffer(), badge).0,
            expected_colour
        );
    }

    #[test]
    fn the_overview_collapses_to_the_badge_when_the_content_has_no_rows() {
        let state = state_with_health(Tab::Overview, Some(PSI_SOME_HIGH));

        let text = text_lines(&state, 40, 8).join("\n");

        assert!(
            text.contains("● high") && !text.contains("Verdict"),
            "{text}"
        );
    }

    #[rstest]
    #[case::overview(Tab::Overview, "j/k  panel   i  explain")]
    #[case::processes(Tab::Processes, "j/k  navigate   Enter  details   i  explain")]
    #[case::devices(Tab::Devices, "j/k  navigate   a/d  on/off   i  explain")]
    #[case::tuning(Tab::Tuning, "j/k  navigate   Enter  change   s  save on boot")]
    fn footers_keep_a_few_hints_and_end_with_help(#[case] tab: Tab, #[case] tab_hints: &str) {
        for (width, height) in [(120, 40), (80, 24)] {
            let state = state_on(tab, Scenario::NoOverlay);

            let lines = text_lines(&state, width, height);

            let (row, line) = line_with(&lines, tab_hints);
            assert!(line.trim_end().ends_with("q  quit   ?  help"), "{line}");
            assert!(
                lines[row + 1..].iter().all(|line| line.trim().is_empty()),
                "{}",
                lines.join("\n")
            );
        }
    }

    #[test]
    fn narrow_terminals_drop_tab_hints_before_the_closing_ones() {
        let state = state_on(Tab::Devices, Scenario::NoOverlay);

        let text = text_lines(&state, 20, 24).join("\n");

        assert!(text.contains("q  quit"), "{text}");
        assert!(text.contains("?  help"), "{text}");
        assert!(!text.contains("explain"), "{text}");
    }

    #[test]
    fn status_message_wraps_instead_of_being_cut_at_120_columns() {
        const MESSAGE: &str =
            "run with sudo to change swap: swapon and swapoff need root, so start swaptop again";
        let mut state = state_on(Tab::Devices, Scenario::NoOverlay);
        state.set_error(MESSAGE.to_string());

        let lines = text_lines(&state, 120, 40);

        let (hint_row, _) = line_with(&lines, "on/off");
        let (error_row, error_line) = line_with(&lines, "run with sudo");
        assert_eq!(error_row, hint_row + 1, "{}", lines.join("\n"));
        assert!(error_line.contains(MESSAGE), "{error_line}");
    }

    #[test]
    fn error_and_quit_hint_survive_a_one_row_footer() {
        let mut state = state_on(Tab::Devices, Scenario::NoOverlay);
        state.set_error("no root".to_string());

        let text = text_lines(&state, 40, 8).join("\n");

        assert!(text.contains("no root"), "{text}");
    }

    #[test]
    fn error_wider_than_the_bar_wraps_onto_two_rows() {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);
        state.set_error("x".repeat(60));

        let lines = text_lines(&state, 40, 24);

        let (first_row, _) = line_with(&lines, "xxx");
        assert!(lines[first_row + 1].contains("xxx"), "{}", lines.join("\n"));
    }

    #[test]
    fn the_footer_offers_no_help_under_a_modal_that_owns_the_keyboard() {
        let state = state_on(Tab::Processes, Scenario::ProcessDetail);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            !text.contains("explain") && !text.contains("?  help"),
            "{text}"
        );
    }

    #[test]
    fn collecting_note_gives_way_before_the_history_reaches_it() {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);
        state.start_time -= std::time::Duration::from_secs(100);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("collecting"), "{text}");
    }

    #[test]
    fn filter_mode_swaps_the_tab_hints() {
        let state = state_on(Tab::Processes, Scenario::Filter);

        let lines = text_lines(&state, 120, 40);

        let (_, line) = line_with(&lines, "Enter/Esc");
        assert!(line.contains("Backspace  delete char"), "{line}");
        assert!(
            !line.contains("q  quit") && !line.contains("?  help"),
            "{line}"
        );
    }

    #[test]
    fn dynamic_pager_warning_sits_below_the_device_table_and_its_details() {
        let mut state = state_on(Tab::Devices, Scenario::NoOverlay);
        state.capabilities.can_swap_on = false;

        let lines = text_lines(&state, 120, 40);

        let (warning_row, _) = line_with(&lines, "Managed by dynamic_pager");
        let (details_row, _) = line_with(&lines, "Using 1 GiB of 4 GiB");
        assert!(warning_row > details_row, "{}", lines.join("\n"));
        assert!(
            lines[details_row + 1..warning_row]
                .iter()
                .any(|line| line.starts_with('└')),
            "{}",
            lines.join("\n")
        );
    }

    #[test]
    fn process_detail_hints_use_key_badges() {
        let state = state_on(Tab::Processes, Scenario::ProcessDetail);

        let terminal = draw(&state, 120, 40);

        let buffer = terminal.backend().buffer();
        assert_eq!(style_of(buffer, " k "), KEY_HINT);
        assert_eq!(style_of(buffer, " Esc/q "), KEY_HINT);
        let text = buffer_text(buffer);
        assert!(!text.contains("[k]") && !text.contains("[Esc/q]"), "{text}");
    }

    #[test]
    fn process_detail_kill_confirmation_uses_key_badges() {
        let state = state_on(Tab::Processes, Scenario::ProcessDetailConfirmingKill);

        let terminal = draw(&state, 120, 40);

        let buffer = terminal.backend().buffer();
        assert_eq!(style_of(buffer, " y "), KEY_HINT);
        assert_eq!(style_of(buffer, " n "), KEY_HINT);
    }

    const GIB: u64 = 1024 * 1024 * 1024;

    fn zram_device(used_percent: u64) -> SwapDevice {
        SwapDevice {
            path: "/dev/zram0".into(),
            total: 6 * GIB,
            used: 6 * GIB * used_percent / 100,
            priority: 100,
            kind: SwapKind::Zram,
            active: true,
            compressed: Some(CompressedSwap {
                original: 6 * GIB,
                ram_used: 3 * GIB / 2,
                disksize: Some(6 * GIB),
                algorithm: Some("zstd".into()),
                incompressible: Some(142 * 1024 * 1024),
            }),
        }
    }

    fn state_with_zram(used_percent: u64, selected: usize) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![zram_device(used_percent), make_device("/dev/nvme0n1p1")];
        snapshot.zswap = Some(ZswapStatus {
            enabled: true,
            compressor: Some("lz4".into()),
            max_pool_percent: Some(20),
            pool: Some(412 * 1024 * 1024),
            stored: Some(GIB),
            ..ZswapStatus::default()
        });
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.active_tab = Tab::Devices;
        state.selected_device = selected;
        state
    }

    #[rstest]
    fn zram_details_render_without_panicking(
        #[values(0, 1)] selected: usize,
        #[values(100, 10)] used_percent: u64,
        #[values((120, 40), (80, 24), (40, 8), (1, 1))] size: (u16, u16),
    ) {
        let state = state_with_zram(used_percent, selected);

        draw(&state, size.0, size.1);
    }

    #[test]
    fn a_full_zram_shows_its_columns_and_the_overflow_warning() {
        let state = state_with_zram(100, 0);

        let lines = text_lines(&state, 120, 40);

        let (_, header) = line_with(&lines, "In RAM");
        assert!(
            header.contains("Ratio") && header.contains("Algo"),
            "{header}"
        );
        let (_, row) = line_with(&lines, "/dev/zram0   ");
        assert!(
            row.contains("zram")
                && row.contains("1.5 GiB")
                && row.contains("4.0x")
                && row.contains("zstd"),
            "{row}"
        );
        let (_, partition_row) = line_with(&lines, "/dev/nvme0n1p1   ");
        assert!(
            partition_row.contains("partition") && partition_row.contains(" -  "),
            "{partition_row}"
        );
        let (title_row, title) = line_with(&lines, "├");
        assert!(
            title.contains(" /dev/zram0 ") && title.trim_end().ends_with('┤'),
            "{title}"
        );
        assert!(
            lines[title_row - 1].contains("/dev/nvme0n1p1"),
            "{}",
            lines.join("\n")
        );
        let text = lines.join("\n");
        assert!(
            text.contains("▲ Full. New swap goes to /dev/nvme0n1p1 (disk, slower)."),
            "{text}"
        );
        assert!(
            text.contains(
                "Holds 6 GiB of pages in 1.5 GiB of RAM (4.0x with zstd), saving 4.5 GiB."
            ),
            "{text}"
        );
        assert!(
            text.contains("Max size 6 GiB (disksize). Incompressible pages: 142 MiB."),
            "{text}"
        );
        assert!(text.contains("zswap: on · lz4"), "{text}");
    }

    #[rstest]
    #[case::wide(120, true)]
    #[case::narrow(80, false)]
    fn with_zswap_on_the_activity_box_tells_the_disk_from_the_pool(
        #[case] width: u16,
        #[case] pool_shown: bool,
    ) {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);
        state.zswap = Some(ZswapStatus {
            enabled: true,
            ..ZswapStatus::default()
        });
        let start = std::time::Instant::now();
        for (secs, stored) in [(0, 0), (1, 1200)] {
            let disk_pages = secs * 31;
            state.health.push(
                start + std::time::Duration::from_secs(secs),
                &crate::platform::KernelMemoryStats {
                    counters: Some(crate::platform::VmCounters {
                        swap_in: disk_pages,
                        swap_out: secs * 7,
                        major_faults: 0,
                    }),
                    ..crate::platform::KernelMemoryStats::default()
                },
                state.max_history,
            );
            state.health.push_zswap(
                start + std::time::Duration::from_secs(secs),
                Some(crate::platform::ZswapCounters {
                    stored_pages: stored,
                    loaded_pages: 0,
                    written_back_pages: None,
                }),
            );
        }

        let text = text_lines(&state, width, 40).join("\n");

        assert!(text.contains("in from disk     31 pg/s"), "{text}");
        assert!(text.contains("out to disk       7 pg/s"), "{text}");
        assert_eq!(text.contains("pool 1.2k"), pool_shown, "{text}");

        let compact = text_lines(&state, 80, 24).join("\n");
        assert!(
            compact.contains("disk in 31  out 7  pool in 0  out 1.2k pg/s"),
            "{compact}"
        );

        let narrower = text_lines(&state, 60, 24).join("\n");
        assert!(narrower.contains("disk in 31  out 7 pg/s"), "{narrower}");
        assert!(!narrower.contains("faults"), "{narrower}");
    }

    #[test]
    fn every_zram_sharing_the_top_priority_shows_the_warning() {
        let mut state = state_with_zram(100, 1);
        let mut second = zram_device(100);
        second.path = "/dev/zram1".into();
        state.devices.insert(1, second);
        state.selected_device = 1;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains(" /dev/zram1 "), "{text}");
        assert!(
            text.contains("▲ Full. New swap goes to /dev/nvme0n1p1"),
            "{text}"
        );
    }

    #[test]
    fn many_destinations_are_cut_so_the_disk_qualifier_still_fits_at_80_columns() {
        let mut state = state_with_zram(100, 0);
        for name in ["/swap_a", "/swap_b", "/swap_c"] {
            let mut file = make_device(name);
            file.kind = SwapKind::File;
            state.devices.push(file);
        }

        let text = text_lines(&state, 80, 24).join("\n");

        assert!(
            text.contains("New swap goes to /dev/nvme0n1p1, /swap_a, 2 more (disk, slower)."),
            "{text}"
        );
    }

    #[test]
    fn a_zram_with_room_shows_no_warning() {
        let state = state_with_zram(40, 0);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("Holds 6 GiB"), "{text}");
        assert!(!text.contains("Full."), "{text}");
    }

    #[test]
    fn the_partition_details_name_the_zram_it_takes_the_overflow_from() {
        let state = state_with_zram(100, 1);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains(" /dev/nvme0n1p1 "), "{text}");
        assert!(
            text.contains("Takes the overflow from /dev/zram0."),
            "{text}"
        );
        assert!(text.contains("partition · 4 GiB · priority -1"), "{text}");
        assert!(text.contains("Using 1 GiB of 4 GiB, 3 GiB free."), "{text}");
        assert!(!text.contains("Holds 6 GiB"), "{text}");
    }

    #[test]
    fn without_zram_the_table_has_no_compression_columns_and_the_details_still_show() {
        let state = state_on(Tab::Devices, Scenario::NoOverlay);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            !text.contains("In RAM") && !text.contains("Ratio"),
            "{text}"
        );
        assert!(text.contains("partition · 4 GiB · priority -1"), "{text}");
    }

    #[test]
    fn the_compression_columns_give_way_to_the_path_on_an_80_column_terminal() {
        let state = state_with_zram(100, 0);

        let lines = text_lines(&state, 80, 24);

        let text = lines.join("\n");
        assert!(!text.contains("In RAM"), "{text}");
        assert!(
            text.contains("/dev/nvme0n1p1") && text.contains("Holds 6 GiB"),
            "{text}"
        );
    }

    #[test]
    fn the_details_stay_hidden_on_a_40x8_terminal() {
        let state = state_with_zram(100, 0);

        let lines = text_lines(&state, 40, 8);

        let text = lines.join("\n");
        assert!(!text.contains("Holds") && !text.contains("Full."), "{text}");
    }

    #[test]
    fn the_overview_swap_gauge_says_when_zram_is_full() {
        let mut state = state_with_zram(100, 0);
        state.active_tab = Tab::Overview;
        let roomy = {
            let mut state = state_with_zram(40, 0);
            state.active_tab = Tab::Overview;
            state
        };

        let full = text_lines(&state, 120, 40).join("\n");
        let free = text_lines(&roomy, 120, 40).join("\n");

        assert!(full.contains("zram full"), "{full}");
        assert!(!free.contains("zram full"), "{free}");
    }

    #[test]
    fn the_zram_full_hint_outlives_the_percentage_on_a_narrow_gauge() {
        let mut state = state_with_zram(100, 0);
        state.active_tab = Tab::Overview;

        let text = text_lines(&state, 40, 24).join("\n");

        assert!(text.contains("Swap  zram full"), "{text}");
        assert!(!text.contains("(65%)"), "{text}");
    }

    #[test]
    fn a_full_partition_on_top_gets_the_warning_without_the_zram_hint() {
        let mut state = state_with_zram(100, 1);
        state.devices[0].priority = -5;
        state.devices[0].used = 0;
        state.devices[1].priority = 100;
        state.devices[1].used = state.devices[1].total;
        state.selected_device = 1;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("▲ Full. New swap goes to /dev/zram0."),
            "{text}"
        );
        state.active_tab = Tab::Overview;
        assert!(!text_lines(&state, 120, 40).join("\n").contains("zram full"));
    }

    #[test]
    fn the_compression_columns_appear_exactly_at_the_width_they_need() {
        let state = state_with_zram(40, 0);

        assert!(text_lines(&state, 101, 40).join("\n").contains("In RAM"));
        assert!(!text_lines(&state, 100, 40).join("\n").contains("In RAM"));
    }

    #[test]
    fn path_cursor_sits_after_the_last_accented_character() {
        let mut state = state_on(Tab::Devices, Scenario::CreateSwapForm);
        if let Overlay::CreateSwap(modal) = &mut state.overlay {
            modal.path_input = tui_input::Input::from("/é");
        }

        let mut terminal = draw(&state, 120, 40);

        let buffer = terminal.backend().buffer().clone();
        let path_row = (0..buffer.area.height)
            .find(|row| {
                (0..buffer.area.width)
                    .map(|column| buffer[(column, *row)].symbol())
                    .collect::<String>()
                    .contains("Path:")
            })
            .expect("the form shows a Path row");
        let bracket_column = (0..buffer.area.width)
            .find(|column| buffer[(*column, path_row)].symbol() == "[")
            .expect("the Path value opens with a bracket");
        let cursor = terminal.get_cursor_position().unwrap();
        assert_eq!(cursor, Position::new(bracket_column + 1 + 2, path_row));
    }

    fn zram_state(tab: Tab, scenario: Scenario) -> AppState {
        let mut state = state_on(tab, scenario);
        let mut snapshot = make_snapshot();
        let mut zram = make_device("/dev/zram0");
        zram.kind = crate::platform::SwapKind::Zram;
        snapshot.devices = vec![zram];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state
    }

    #[test]
    fn tuning_table_lists_every_setting_with_current_default_and_persisted() {
        let state = state_on(Tab::Tuning, Scenario::NoOverlay);

        let lines = text_lines(&state, 120, 40);

        let (header_row, header) = line_with(&lines, "Setting");
        for title in ["Current", "Default", "Persisted"] {
            assert!(header.contains(title), "{header}");
        }
        let expected_rows = [
            ("vm.swappiness", ["60", "60", "-"]),
            ("vm.vfs_cache_pressure", ["100", "100", "-"]),
            (
                "vm.watermark_scale_factor",
                ["125", "10", "/etc/sysctl.d/99-zram.conf"],
            ),
            ("vm.page-cluster", ["0", "3", "/etc/sysctl.d/99-zram.conf"]),
            ("vm.min_free_kbytes", ["-", "auto", "-"]),
            ("zswap.enabled", ["N", "config", "kernel cmdline"]),
            ("zswap.compressor", ["zstd", "config", "-"]),
            ("zswap.max_pool_percent", ["20", "20", "-"]),
        ];
        for (offset, (name, cells)) in expected_rows.iter().enumerate() {
            let line = &lines[header_row + 1 + offset];
            let columns: Vec<&str> = line
                .trim_matches(|character: char| character == '│' || character.is_whitespace())
                .trim_start_matches('▶')
                .split_whitespace()
                .collect();
            assert_eq!(columns[0], *name, "{line}");
            assert_eq!(columns[1..].join(" "), cells.join(" "), "{line}");
        }
    }

    #[test]
    fn tuning_marks_the_selected_setting_and_titles_its_explanation_with_the_range() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);

        let first = text_lines(&state, 120, 40);
        assert!(line_with(&first, "▶ vm.swappiness").1.contains("60"));
        assert!(
            line_with(&first, " vm.swappiness (0 to 200) ")
                .1
                .starts_with('┌'),
            "{}",
            first.join("\n")
        );

        state.tuning.selected = 4;
        let fifth = text_lines(&state, 120, 40).join("\n");
        assert!(
            fifth.contains(" vm.min_free_kbytes (1024 to 1048576) "),
            "{fifth}"
        );
        assert!(fifth.contains("Memory the kernel keeps free"), "{fifth}");
    }

    #[test]
    fn tuning_explanation_adapts_to_zram() {
        let without = text_lines(&state_on(Tab::Tuning, Scenario::NoOverlay), 120, 40).join("\n");
        let with = text_lines(&zram_state(Tab::Tuning, Scenario::NoOverlay), 120, 40).join("\n");

        assert!(without.contains("Swap on disk is random IO"), "{without}");
        assert!(!without.contains("You use zram"), "{without}");
        assert!(with.contains("You use zram"), "{with}");
        assert!(!with.contains("Swap on disk is random IO"), "{with}");
    }

    #[test]
    fn tuning_ignores_a_zram_device_that_is_not_active() {
        let mut state = zram_state(Tab::Tuning, Scenario::NoOverlay);
        state.devices[0].active = false;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("You use zram"), "{text}");
    }

    #[test]
    fn tuning_without_root_says_it_is_read_only() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.is_root = false;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("Read-only: run as root (sudo swaptop) to change settings"),
            "{text}"
        );
    }

    #[test]
    fn tuning_zswap_rows_say_to_use_the_kernel_command_line() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.tuning.selected = 5;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains(" zswap.enabled (read-only) "), "{text}");
        assert!(
            text.contains("Read-only: boot with zswap.enabled=<value>"),
            "{text}"
        );
    }

    #[test]
    fn the_longest_zswap_hint_fits_an_80_column_terminal() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.tuning.selected = crate::platform::TunableId::ALL.len() - 1;

        let text = text_lines(&state, 80, 24).join("\n");

        assert!(
            text.contains("Read-only: boot with zswap.accept_threshold_percent=<value>"),
            "{text}"
        );
    }

    #[test]
    fn tuning_editor_shows_the_typed_value_and_where_s_saves_it() {
        let state = state_on(Tab::Tuning, Scenario::TuningEdit);

        let lines = text_lines(&state, 120, 40);

        let (_, line) = line_with(&lines, "Change: [60_]");
        assert!(
            line.contains("applies now; s then saves it to /etc/sysctl.d/90-swaptop.conf"),
            "{line}"
        );
        let text = lines.join("\n");
        assert!(
            text.contains("Enter  apply") && text.contains("Esc  cancel"),
            "{text}"
        );
        assert!(!text.contains("save on boot"), "{text}");
    }

    #[test]
    fn tuning_warns_when_the_boot_value_differs_from_the_live_one() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.handle_action(Action::TuningLoaded(
            crate::app::test_helpers::make_tuning_snapshot_with(
                crate::platform::TunableId::PageCluster,
                "3",
            ),
        ));
        state.tuning.selected = 3;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("At the next boot this becomes 0 (/etc/sysctl.d/99-zram.conf)."),
            "{text}"
        );
    }

    #[test]
    fn tuning_keeps_the_explanation_visible_at_80_by_24() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.is_root = false;

        let lines = text_lines(&state, 80, 24);

        let text = lines.join("\n");
        assert!(text.contains(" vm.swappiness (0 to 200) "), "{text}");
        assert!(text.contains("How willing the kernel is to swap"), "{text}");
        assert!(
            text.contains("Read-only") || text.contains("changed"),
            "{text}"
        );
        assert!(
            lines.iter().all(|line| line.chars().count() <= 80),
            "{text}"
        );
    }

    #[test]
    fn tuning_scrolls_to_keep_the_selected_setting_visible_when_short_on_rows() {
        let mut state = state_on(Tab::Tuning, Scenario::NoOverlay);
        state.tuning.selected = 7;

        let text = text_lines(&state, 80, 24).join("\n");

        assert!(text.contains("▶ zswap.max_pool_percent"), "{text}");
    }

    #[test]
    fn tuning_keeps_every_explanation_line_at_80_by_24_in_the_worst_case() {
        let mut state = zram_state(Tab::Tuning, Scenario::NoOverlay);
        state.is_root = false;
        state.handle_action(Action::TuningLoaded(
            crate::app::test_helpers::make_tuning_snapshot_with(
                crate::platform::TunableId::PageCluster,
                "3",
            ),
        ));
        state.tuning.selected = 3;

        let text = text_lines(&state, 80, 24).join("\n");

        for expected in [
            "Swap readahead as a power of two",
            "At the next boot this becomes 0",
            "Suggested 0",
            "Read-only: run as root",
        ] {
            assert!(text.contains(expected), "{expected:?} missing:\n{text}");
        }
    }

    #[test]
    fn at_80_by_24_the_zswap_swappiness_note_is_not_cut() {
        let mut state = zram_state(Tab::Tuning, Scenario::NoOverlay);
        state.devices.clear();
        state.zswap = Some(crate::platform::ZswapStatus {
            enabled: true,
            compressor: None,
            ..Default::default()
        });
        state.handle_action(Action::TuningLoaded(
            crate::app::test_helpers::make_tuning_snapshot_with(TunableId::Swappiness, "60"),
        ));

        let text = text_lines(&state, 80, 24).join("\n");

        assert!(text.contains("in-memory swap."), "{text}");
    }

    #[test]
    fn the_focused_setup_block_offers_only_the_keys_that_act_on_it() {
        let mut state = state_with_two_advices();
        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningUp);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("i  explain"), "{text}");
        assert!(!text.contains("save on boot"), "{text}");
    }

    /// Two rules apply: swappiness 15 and page-cluster 3 with swap on zram only.
    fn state_with_two_advices() -> AppState {
        let mut state = make_zram_tuning_state();
        state.handle_action(Action::TuningLoaded(
            crate::app::test_helpers::make_tuning_snapshot_with(TunableId::PageCluster, "3"),
        ));
        let mut snapshot = state.tuning.snapshot().cloned().unwrap();
        snapshot.set_current(TunableId::Swappiness, 15);
        state.handle_action(Action::TuningLoaded(snapshot));
        state
    }

    #[rstest]
    fn tuning_with_advice_renders_at_every_size(
        #[values((120, 40), (80, 24), (40, 8), (1, 1))] size: (u16, u16),
        #[values(false, true)] focused: bool,
    ) {
        let mut state = state_with_two_advices();
        if focused {
            state.set_tuning_setup_visible(true);
            state.handle_action(Action::TuningUp);
        }
        draw(&state, size.0, size.1);
    }

    #[test]
    fn tuning_shows_the_swap_setup_above_the_table() {
        let state = state_with_two_advices();

        let lines = text_lines(&state, 120, 40);

        let (block_row, _) = line_with(&lines, " Swap setup: zram only ");
        let (table_row, _) = line_with(&lines, " Kernel memory settings ");
        assert!(block_row < table_row);
        line_with(
            &lines,
            "Raise vm.swappiness to 180: vm.swappiness is 15 with zram only",
        );
        line_with(
            &lines,
            "Set vm.page-cluster to 0: vm.page-cluster is 3 with zram active",
        );
        assert!(line_with(&lines, "▶ vm.swappiness").1.contains("15 → 180"));
        line_with(&lines, "Suggested 180: vm.swappiness is 15 with zram only");
    }

    #[test]
    fn at_80_by_24_the_table_title_carries_the_setup_and_keeps_its_rows() {
        let state = state_with_two_advices();

        let lines = text_lines(&state, 80, 24);

        let text = lines.join("\n");
        assert!(!text.contains(" Swap setup: "), "{text}");
        let (title_row, _) = line_with(
            &lines,
            " Kernel memory settings · swap: zram only, 2 suggestions ",
        );
        for (offset, name) in [
            "vm.swappiness",
            "vm.vfs_cache_pressure",
            "vm.watermark_scale_factor",
            "vm.page-cluster",
            "vm.min_free_kbytes",
        ]
        .iter()
        .enumerate()
        {
            assert!(lines[title_row + 2 + offset].contains(name), "{text}");
        }
        line_with(&lines, "Suggested 180");
    }

    #[rstest]
    #[case::none(Scenario::NoOverlay, "swap: disk only, no change ")]
    fn the_table_title_says_no_change(#[case] scenario: Scenario, #[case] title: &str) {
        let text = text_lines(&state_on(Tab::Tuning, scenario), 80, 24).join("\n");

        assert!(text.contains(title), "{text}");
    }

    #[test]
    fn the_focused_table_title_is_highlighted_and_explains_at_80_by_24() {
        let mut state = state_with_two_advices();
        state.set_tuning_setup_visible(tuning_setup_visible(Rect::new(0, 0, 80, 24), &state));
        state.handle_action(Action::TuningUp);

        let buffer = draw(&state, 80, 24).backend().buffer().clone();
        assert_eq!(style_of(&buffer, "Kernel memory").0, Color::Cyan);
        assert!(!buffer_text(&buffer).contains('▶'));

        state.handle_action(Action::ExplainSelected);
        let text = text_lines(&state, 80, 24).join("\n");
        assert!(text.contains("Swap setup: zram only"), "{text}");
    }

    #[rstest]
    fn moving_the_selection_does_not_move_the_table(#[values(30, 31, 32, 33)] height: u16) {
        let table_row = |selected: usize| {
            let mut state = state_with_two_advices();
            state.tuning.selected = selected;
            line_with(&text_lines(&state, 120, height), " Kernel memory settings").0
        };

        let rows: Vec<usize> = (0..TunableId::ALL.len()).map(table_row).collect();

        assert!(rows.iter().all(|row| *row == rows[0]), "{rows:?}");
    }

    #[test]
    fn the_focused_setup_block_takes_the_highlight_from_the_table() {
        let mut state = state_with_two_advices();
        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningUp);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains('▶'), "{text}");
        let buffer = draw(&state, 120, 40).backend().buffer().clone();
        assert_eq!(style_of(&buffer, "Swap setup").0, Color::Cyan);
    }

    #[test]
    fn the_setup_block_says_when_nothing_is_suggested() {
        let state = state_on(Tab::Tuning, Scenario::NoOverlay);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains(" Swap setup: disk only "), "{text}");
        assert!(text.contains("No change suggested."), "{text}");
    }

    #[test]
    fn the_setup_block_waits_for_the_first_snapshot() {
        let mut state = AppState::new(make_caps(), true);
        state.active_tab = Tab::Tuning;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("Swap setup"), "{text}");
    }

    use crate::platform::{BootOrigin, BootOrigins, ExistingTarget, TargetInspection, TunableId};

    fn fstab_origin(line: &str) -> BootOrigin {
        BootOrigin::Fstab { line: line.into() }
    }

    /// The devices of a typical machine: a zram that zram-generator creates, a partition
    /// listed in fstab and a swap file nothing lists.
    fn state_with_boot_origins(selected: usize) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![
            SwapDevice {
                kind: SwapKind::Zram,
                priority: 100,
                ..make_device("/dev/zram0")
            },
            SwapDevice {
                kind: SwapKind::Partition,
                ..make_device("/dev/nvme0n1p1")
            },
            SwapDevice {
                kind: SwapKind::File,
                priority: 0,
                ..make_device("/swap1")
            },
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        let origins: BootOrigins = [
            ("/dev/zram0".into(), BootOrigin::ZramGenerator),
            (
                "/dev/nvme0n1p1".into(),
                fstab_origin("/dev/disk/by-uuid/31a3c266 none swap sw 0 0"),
            ),
        ]
        .into_iter()
        .collect();
        state.handle_action(Action::UpdateBootOrigins(Some(origins)));
        state.active_tab = Tab::Devices;
        state.selected_device = selected;
        state
    }

    #[test]
    fn the_boot_column_names_each_origin_and_flags_the_swap_that_is_lost() {
        let state = state_with_boot_origins(2);

        let lines = text_lines(&state, 120, 40);

        let (_, header) = line_with(&lines, "Path");
        assert!(header.contains("Status     Boot"), "{header}");
        let (_, zram) = line_with(&lines, "/dev/zram0");
        assert!(zram.contains("zram-gen"), "{zram}");
        let (_, partition) = line_with(&lines, "/dev/nvme0n1p1  ");
        assert!(partition.contains("fstab ✓"), "{partition}");
        let (_, file) = line_with(&lines, "/swap1  ");
        assert!(file.contains("✗ lost"), "{file}");
    }

    #[test]
    fn the_boot_cells_use_the_status_colours() {
        let state = state_with_boot_origins(0);

        let terminal = draw(&state, 120, 40);

        let buffer = terminal.backend().buffer();
        assert_eq!(style_of(buffer, "fstab ✓").0, Color::Green);
        assert_eq!(style_of(buffer, "✗ lost").0, Color::Red);
    }

    #[test]
    fn the_panel_of_a_lost_swap_warns_and_says_how_to_fix_it() {
        let state = state_with_boot_origins(2);

        let lines = text_lines(&state, 120, 40);

        let (warning_row, _) = line_with(
            &lines,
            "▲ Not in /etc/fstab: this swap will be off after the next reboot.",
        );
        assert!(
            lines[warning_row + 1].contains("Press b to add it."),
            "{}",
            lines.join("\n")
        );
    }

    #[test]
    fn without_root_the_panel_says_to_run_as_root_first() {
        let mut state = state_with_boot_origins(2);
        state.is_root = false;

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("Run swaptop as root and press b to add it."),
            "{text}"
        );
    }

    #[test]
    fn the_panel_of_a_listed_swap_shows_its_line_and_does_not_warn() {
        let state = state_with_boot_origins(1);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("In /etc/fstab: /dev/disk/by-uuid/31a3c266 none swap sw 0 0"),
            "{text}"
        );
        assert!(
            !text.contains("will be off after the next reboot"),
            "{text}"
        );
    }

    #[test]
    fn the_panel_of_a_generated_zram_says_who_creates_it() {
        let state = state_with_boot_origins(0);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("Created at boot by zram-generator."),
            "{text}"
        );
    }

    #[test]
    fn at_80_columns_the_boot_column_gives_way_but_the_warning_stays() {
        let state = state_with_boot_origins(2);

        let text = text_lines(&state, 80, 24).join("\n");

        assert!(!text.contains("Boot"), "{text}");
        assert!(text.contains("will be off after the next reboot"), "{text}");
    }

    #[test]
    fn the_boot_column_appears_exactly_at_the_width_it_needs() {
        let state = state_with_boot_origins(2);

        assert!(text_lines(&state, 85, 40).join("\n").contains("Boot"));
        assert!(!text_lines(&state, 84, 40).join("\n").contains("Boot"));
    }

    #[test]
    fn before_the_boot_configuration_is_read_the_column_is_a_dash_and_nothing_warns() {
        let state = state_on(Tab::Devices, Scenario::NoOverlay);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("lost"), "{text}");
    }

    #[test]
    fn the_add_confirmation_shows_the_exact_line_and_the_backup() {
        let state = state_on(Tab::Devices, Scenario::ConfirmAddToFstab);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("Persist /swapfile on boot"), "{text}");
        assert!(
            text.contains("+ /swapfile  none  swap  defaults,pri=0  0  0"),
            "{text}"
        );
        assert!(
            text.contains("A backup is saved as /etc/fstab.swaptop.bak"),
            "{text}"
        );
    }

    #[test]
    fn the_remove_confirmation_shows_the_line_that_goes() {
        let mut state = state_with_boot_origins(1);
        state.overlay = Overlay::ConfirmDeviceOp(DeviceOpRequest {
            path: "/dev/nvme0n1p1".into(),
            kind: DeviceOpKind::RemoveFromFstab,
            priority: None,
        });

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("Remove /dev/nvme0n1p1 from boot"), "{text}");
        assert!(
            text.contains("- /dev/disk/by-uuid/31a3c266 none swap sw 0 0"),
            "{text}"
        );
    }

    #[test]
    fn the_delete_confirmation_offers_the_fstab_line_of_the_file() {
        let state = state_on(Tab::Devices, Scenario::ConfirmOffDeleteWithFstabLine);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("[x] also remove its /etc/fstab line"),
            "{text}"
        );
        assert!(text.contains("- /swapfile none swap sw 0 0"), "{text}");
        assert!(text.contains(" fstab "), "{text}");
    }

    #[test]
    fn the_delete_confirmation_of_an_unlisted_file_has_no_fstab_offer() {
        let state = state_on(Tab::Devices, Scenario::ConfirmOffDelete);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(!text.contains("fstab"), "{text}");
    }

    fn wizard_state(path: &str, found: Option<TargetInspection>) -> AppState {
        let mut state = state_with_boot_origins(0);
        let mut modal = CreateSwapModal {
            path_input: tui_input::Input::from(path),
            ..CreateSwapModal::default()
        };
        if let Some(found) = found {
            modal.target.accept(found, path);
        }
        state.overlay = Overlay::CreateSwap(Box::new(modal));
        state
    }

    fn ext4_with_room(path: &str) -> TargetInspection {
        TargetInspection {
            path: path.into(),
            directory_exists: true,
            filesystem: Some("ext4".into()),
            free_bytes: Some(112 * 1024 * 1024 * 1024),
            existing: ExistingTarget::Missing,
            btrfs_nodatacow: None,
        }
    }

    #[test]
    fn the_wizard_shows_the_hints_the_checkbox_and_the_line_it_will_write() {
        let state = wizard_state("/swap1", Some(ext4_with_room("/swap1")));

        let lines = text_lines(&state, 120, 40);

        let (_, path) = line_with(&lines, "Path:");
        assert!(path.contains("ext4 · 112 GiB free"), "{path}");
        let (_, size) = line_with(&lines, "Size:");
        assert!(size.contains("suggested: 4 GiB"), "{size}");
        let (_, priority) = line_with(&lines, "Priority:");
        assert!(priority.contains("zram0 uses 100"), "{priority}");
        let (_, on_boot) = line_with(&lines, "On boot:");
        assert!(on_boot.contains("[x] add to /etc/fstab"), "{on_boot}");
        line_with(&lines, "+ /swap1  none  swap  defaults,pri=0  0  0");
    }

    #[test]
    fn the_wizard_fits_the_hints_at_80_columns() {
        let state = wizard_state("/swap1", Some(ext4_with_room("/swap1")));

        let lines = text_lines(&state, 80, 24);

        let (_, path) = line_with(&lines, "Path:");
        assert!(path.contains("ext4"), "{path}");
        line_with(&lines, "On boot:");
        line_with(&lines, "[  Create  ]");
    }

    #[test]
    fn unticking_on_boot_removes_the_line_preview() {
        let mut state = wizard_state("/swap1", None);
        if let Overlay::CreateSwap(modal) = &mut state.overlay {
            modal.on_boot = false;
        }

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("[ ] add to /etc/fstab"), "{text}");
        assert!(!text.contains("+ /swap1"), "{text}");
    }

    #[test]
    fn a_btrfs_directory_that_is_copy_on_write_is_flagged_in_the_wizard() {
        let found = TargetInspection {
            filesystem: Some("btrfs".into()),
            btrfs_nodatacow: Some(false),
            ..ext4_with_room("/swap1")
        };
        let state = wizard_state("/swap1", Some(found));

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(
            text.contains("btrfs: the directory is copy-on-write"),
            "{text}"
        );
    }

    #[test]
    fn a_size_that_does_not_fit_is_flagged_next_to_the_field() {
        let found = TargetInspection {
            free_bytes: Some(GIB_FOR_TESTS),
            ..ext4_with_room("/swap1")
        };
        let state = wizard_state("/swap1", Some(found));

        let lines = text_lines(&state, 120, 40);

        let (_, size) = line_with(&lines, "Size:");
        assert!(size.contains("does not fit: 1 GiB free"), "{size}");
    }

    const GIB_FOR_TESTS: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_progress_lists_the_fstab_step_when_on_boot_was_ticked() {
        let mut state = wizard_state("/swap1", None);
        if let Overlay::CreateSwap(modal) = &mut state.overlay {
            modal.mode = CreateSwapMode::Progress {
                steps: StepId::ALL
                    .into_iter()
                    .map(|id| CreateSwapStep {
                        id,
                        status: StepStatus::Done,
                    })
                    .collect(),
                request: request(),
            };
        }

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("Add to /etc/fstab"), "{text}");
    }

    #[test]
    fn an_active_zram_nothing_explains_is_untraced_and_not_called_lost() {
        let mut state = state_with_boot_origins(0);
        state.handle_action(Action::UpdateBootOrigins(Some(BootOrigins::new())));

        let lines = text_lines(&state, 120, 40);

        let (_, zram_row) = line_with(&lines, "/dev/zram0  ");
        assert!(zram_row.contains(" ?"), "{zram_row}");
        assert!(!zram_row.contains("lost"), "{zram_row}");
        let text = lines.join("\n");
        assert!(
            text.contains("swaptop cannot tell how this zram starts at boot"),
            "{text}"
        );
        assert!(
            !text.contains("will be off after the next reboot"),
            "{text}"
        );
    }

    #[rstest]
    #[case::overview(Tab::Overview, "Help \u{b7} Overview", "i  explain the selected panel")]
    #[case::processes(
        Tab::Processes,
        "Help \u{b7} Processes",
        "g  group by app, user or cgroup"
    )]
    #[case::devices(
        Tab::Devices,
        "Help \u{b7} Devices",
        "a  activate (swapon), needs root"
    )]
    fn help_lists_the_keys_and_the_glossary_of_the_current_tab(
        #[case] tab: Tab,
        #[case] title: &str,
        #[case] key_row: &str,
    ) {
        let state = state_on(tab, Scenario::Help);

        for (width, height) in [(120, 40), (80, 24)] {
            let text = text_lines(&state, width, height).join("\n");
            let squeezed = text.split_whitespace().collect::<Vec<_>>().join(" ");

            assert!(text.contains(title), "{text}");
            assert!(
                squeezed.contains(&key_row.split_whitespace().collect::<Vec<_>>().join(" ")),
                "{text}"
            );
            assert!(text.contains("Esc") && text.contains("scroll"), "{text}");
        }
    }

    #[test]
    fn help_scrolls_to_the_agents_section_and_stops_on_the_last_row() {
        let top = text_lines(&state_on(Tab::Overview, Scenario::Help), 120, 40).join("\n");
        let end = text_lines(
            &state_on(Tab::Overview, Scenario::HelpScrolledToTheEnd),
            120,
            40,
        )
        .join("\n");

        assert!(
            top.contains("Overview") && top.contains("select a panel"),
            "{top}"
        );
        assert!(!end.contains("select a panel"), "{end}");
        let Some(crate::help::HelpLine::Text(last_row)) = crate::help::lines(Tab::Overview).pop()
        else {
            panic!("the help ends with the agents paragraph");
        };
        assert!(end.contains(last_row.as_str()), "{end}");
    }

    #[test]
    fn the_glossary_is_cut_by_the_size_of_the_terminal_but_scrolling_reaches_it() {
        let mut state = state_on(Tab::Processes, Scenario::Help);
        let small = text_lines(&state, 80, 24).join("\n");
        assert!(!small.contains("OOM score"), "{small}");

        let oom_row = crate::help::lines(Tab::Processes)
            .iter()
            .position(|row| {
                matches!(row, crate::help::HelpLine::Definition { term: Some(term), .. } if term.contains("OOM"))
            })
            .unwrap();
        state.overlay = Overlay::Help {
            scroll: oom_row - 2,
        };
        let scrolled = text_lines(&state, 80, 24).join("\n");
        assert!(scrolled.contains("OOM score"), "{scrolled}");
    }

    fn state_with_zram_overflow() -> AppState {
        const GIB: u64 = 1024 * 1024 * 1024;
        const MIB: u64 = 1024 * 1024;
        let mut state = state_on(Tab::Devices, Scenario::NoOverlay);
        let mut snapshot = make_snapshot();
        let mut zram = make_device("/dev/zram0");
        zram.kind = SwapKind::Zram;
        zram.priority = 100;
        zram.total = 6 * GIB;
        zram.used = 6 * GIB;
        zram.compressed = Some(CompressedSwap {
            original: 5735 * MIB,
            ram_used: 1510 * MIB,
            disksize: Some(6 * GIB),
            algorithm: Some("zstd".to_string()),
            incompressible: Some(175_500_000),
        });
        snapshot.devices = vec![zram, make_device("/dev/nvme0n1p1")];
        snapshot.zswap = Some(ZswapStatus {
            enabled: false,
            compressor: Some("lzo".to_string()),
            max_pool_percent: Some(20),
            pool: None,
            stored: None,
            ..ZswapStatus::default()
        });
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.overlay = Overlay::Explain {
            target: ExplainTarget::Device {
                path: "/dev/zram0".into(),
            },
            scroll: 0,
        };
        state
    }

    fn scrolled_to(mut state: AppState, scroll: usize) -> AppState {
        if let Overlay::Explain { target, .. } = state.overlay {
            state.overlay = Overlay::Explain { target, scroll };
        }
        state
    }

    /// Every page of the popover, top to bottom, as one text with the box edges removed.
    fn whole_explanation(state: AppState, width: u16, height: u16) -> String {
        let Overlay::Explain { target, .. } = &state.overlay else {
            panic!("no explanation is open");
        };
        let last_row = crate::app::explain::row_count(&state, target) - 1;
        let mut pages = Vec::new();
        let mut state = state;
        for scroll in (0..=last_row).step_by(3) {
            state = scrolled_to(state, scroll);
            pages.push(text_lines(&state, width, height).join("\n"));
        }
        pages
            .join("\n")
            .replace('\u{2502}', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn explaining_a_full_zram_shows_the_summary_and_the_verdict_before_the_detail() {
        let state = state_with_zram_overflow();

        for (width, height) in [(120, 40), (80, 24)] {
            let text = text_lines(&state, width, height).join("\n");

            assert!(text.contains("/dev/zram0"), "{text}");
            assert!(
                text.contains("zram is a swap disk that lives in RAM"),
                "{text}"
            );
            assert!(
                text.contains("It is full, so the kernel now swaps to"),
                "{text}"
            );
            assert!(text.contains("What it is"), "{text}");
        }
    }

    #[test]
    fn scrolling_the_zram_explanation_reaches_every_part_of_it() {
        let text = whole_explanation(state_with_zram_overflow(), 80, 24);

        for expected in [
            "3.8x = 5.6 GiB \u{f7} 1.5 GiB",
            "Max size 6 GiB (disksize) limits the uncompressed size",
            "Incompressible pages 167.4 MiB",
            "zswap (off, compressor lzo, pool of at most 20% of RAM) is a different mechanism",
            "zram-size in /etc/systemd/zram-generator.conf",
            "field 1 (orig_data_size) of /sys/block/zram0/mm_stat",
        ] {
            assert!(text.contains(expected), "{expected:?} missing:\n{text}");
        }
    }

    #[test]
    fn the_popover_grows_to_the_text_on_a_tall_terminal_and_stops_short_of_the_edges() {
        let lines = text_lines(&state_with_zram_overflow(), 120, 60);

        let (top, _) = line_with(&lines, "\u{250c} /dev/zram0");
        let (bottom, _) = line_with(&lines, "scroll");
        assert!(bottom - top > 30, "{}", lines.join("\n"));
        assert!(top >= usize::from(TAB_BAR_HEIGHT), "{}", lines.join("\n"));
        assert!(bottom < lines.len() - 1, "{}", lines.join("\n"));
    }

    #[test]
    fn the_concern_of_an_explanation_is_marked_by_its_level() {
        let state = state_with_zram_overflow();

        let terminal = draw(&state, 120, 40);

        let (foreground, _, _) = style_of(terminal.backend().buffer(), "\u{25b2} It is full");
        assert_eq!(foreground, Color::Yellow);
    }

    #[test]
    fn scrolling_moves_the_text_and_the_footer_names_the_keys() {
        let top = text_lines(&state_with_zram_overflow(), 120, 40).join("\n");
        let scrolled = text_lines(&scrolled_to(state_with_zram_overflow(), 20), 120, 40).join("\n");

        assert!(
            top.contains("zram is a swap disk that lives in RAM and stores"),
            "{top}"
        );
        assert!(
            !scrolled.contains("zram is a swap disk that lives in RAM and stores"),
            "{scrolled}"
        );
        assert!(
            scrolled.contains("j/k") && scrolled.contains("Esc"),
            "{scrolled}"
        );
    }

    #[rstest]
    #[case::ram(Scenario::ExplainRam, "RAM", "MemAvailable")]
    #[case::swap(Scenario::ExplainSwap, "Swap used", "/proc/swaps")]
    #[case::verdict(Scenario::ExplainVerdict, "Verdict", "/proc/vmstat")]
    #[case::pressure(Scenario::ExplainPressure, "Pressure (PSI)", "/proc/pressure/memory")]
    #[case::activity(Scenario::ExplainActivity, "Swap activity", "pswpin")]
    fn each_overview_panel_explains_itself_and_names_its_source(
        #[case] scenario: Scenario,
        #[case] title: &str,
        #[case] source: &str,
    ) {
        let state = state_on(Tab::Overview, scenario);

        let top = text_lines(&state, 120, 40).join("\n");
        let whole = whole_explanation(state, 120, 40);

        assert!(top.contains(title), "{top}");
        assert!(whole.contains("Where the numbers come from"), "{whole}");
        assert!(whole.contains(source), "{whole}");
    }

    #[test]
    fn explaining_a_process_gives_its_name_and_pid() {
        let state = state_on(Tab::Processes, Scenario::ExplainProcess);

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("firefox (PID 42)"), "{text}");
        assert!(text.contains("sits in swap"), "{text}");
    }

    #[rstest]
    #[case::process(Scenario::ExplainEndedProcess, Tab::Processes, "PID 9999")]
    #[case::device(Scenario::ExplainGoneDevice, Tab::Devices, "/dev/gone")]
    fn an_explanation_of_something_that_vanished_says_so(
        #[case] scenario: Scenario,
        #[case] tab: Tab,
        #[case] title: &str,
    ) {
        let text = text_lines(&state_on(tab, scenario), 120, 40).join("\n");

        assert!(
            text.contains(title) && text.contains("no longer in"),
            "{text}"
        );
    }

    #[test]
    fn the_overview_marks_the_focused_panel() {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);
        let marker = design::FOCUS_MARKER;

        let verdict_text = text_lines(&state, 120, 40).join("\n");
        assert!(
            verdict_text.contains(&format!("{marker} Verdict")),
            "{verdict_text}"
        );

        state.overview_panel = OverviewPanel::Ram;
        let ram_text = text_lines(&state, 120, 40);
        assert!(
            ram_text[7].starts_with(marker) || ram_text.iter().any(|line| line.starts_with(marker)),
            "{ram_text:?}"
        );
        assert!(!ram_text.join("\n").contains(&format!("{marker} Verdict")));
    }

    #[test]
    fn explaining_a_tuning_setting_gives_its_values_and_how_to_change_it() {
        let state = state_on(Tab::Tuning, Scenario::ExplainTunable);

        let whole = whole_explanation(state, 120, 40);

        for expected in [
            "vm.swappiness",
            "Current 60. Default 60. swaptop accepts 0 to 200.",
            "Current: /proc/sys/vm/swappiness.",
            "Enter changes it",
        ] {
            assert!(whole.contains(expected), "{expected:?} missing:\n{whole}");
        }
    }

    #[rstest]
    #[case::tuning(
        Tab::Tuning,
        "Help \u{b7} Tuning",
        "Enter change the value, needs root"
    )]
    fn help_covers_the_tuning_tab(#[case] tab: Tab, #[case] title: &str, #[case] key_row: &str) {
        let state = state_on(tab, Scenario::Help);

        let text = text_lines(&state, 120, 40).join("\n");
        let squeezed = text.split_whitespace().collect::<Vec<_>>().join(" ");

        assert!(text.contains(title), "{text}");
        assert!(squeezed.contains(key_row), "{text}");
        assert!(text.contains("Glossary"), "{text}");
    }

    #[test]
    fn the_popovers_leave_the_tab_bar_and_the_footer_visible_on_a_tall_enough_terminal() {
        for scenario in [Scenario::Help, Scenario::ExplainVerdict] {
            let lines = text_lines(&state_on(Tab::Overview, scenario), 100, 24);

            assert!(lines[1].contains("1:Overview"), "{}", lines.join("\n"));
            assert!(lines[23].contains("scroll"), "{}", lines.join("\n"));
        }
    }

    #[test]
    fn an_explanation_that_shrank_under_a_stale_scroll_still_shows_its_text() {
        let mut state = state_on(Tab::Processes, Scenario::ExplainEndedProcess);
        state.overlay = Overlay::Explain {
            target: ExplainTarget::Process { pid: 9999 },
            scroll: 500,
        };

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains("no longer in the process table"), "{text}");
    }

    #[test]
    fn the_compact_overview_marks_the_focused_segment_of_the_metrics_line() {
        let mut state = state_on(Tab::Overview, Scenario::NoOverlay);
        let marker = design::FOCUS_MARKER;

        state.overview_panel = OverviewPanel::Pressure;
        let pressure = text_lines(&state, 80, 24).join("\n");
        assert!(pressure.contains(&format!("{marker}PSI")), "{pressure}");
        assert!(
            !pressure.contains(&format!("{marker}swap in")),
            "{pressure}"
        );

        state.overview_panel = OverviewPanel::Activity;
        let activity = text_lines(&state, 80, 24).join("\n");
        assert!(activity.contains(&format!("{marker}swap in")), "{activity}");
        assert!(!activity.contains(&format!("{marker}PSI")), "{activity}");
    }

    #[rstest]
    #[case::tall(60, true)]
    #[case::compact(24, true)]
    #[case::short(14, false)]
    fn the_overview_says_whether_the_metrics_panels_fit(#[case] rows: u16, #[case] expected: bool) {
        let state = state_on(Tab::Overview, Scenario::NoOverlay);

        let visible = overview_metrics_visible(Rect::new(0, 0, 120, rows), &state);

        assert_eq!(visible, expected);
    }
}
