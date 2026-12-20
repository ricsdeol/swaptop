pub(crate) mod create_swap;
mod design;
mod devices;
mod explain;
mod health;
mod help_overlay;
mod overview;
pub(crate) mod process_detail;
mod processes;
mod statusbar;

use std::rc::Rc;

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    prelude::Rect,
    text::{Line, Span},
    widgets::{Block, Borders, Tabs},
};

use crate::app::{AppState, Overlay, Tab};

pub fn render(frame: &mut Frame, state: &AppState) {
    let area = frame.area();
    let room = area
        .height
        .saturating_sub(TAB_BAR_HEIGHT + 2 * design::OUTER_GAP);
    let layout = build_layout(area, statusbar::height(state, area.width, room));

    render_tabbar(frame, layout[0], state);

    match state.active_tab {
        Tab::Overview => overview::render(frame, layout[1], state),
        Tab::Processes => processes::render(frame, layout[1], state),
        Tab::Devices => devices::render(frame, layout[1], state),
    }

    statusbar::render(frame, layout[2], state);

    render_overlay(frame, layout[1], state);
}

/// Device and wizard modals are centred on the content area, the process detail, the help and
/// the explanations on the frame.
fn render_overlay(frame: &mut Frame, content_area: Rect, state: &AppState) {
    match &state.overlay {
        Overlay::None | Overlay::Filter => {}
        Overlay::ConfirmDeviceOp(pending) => devices::render_confirm(frame, content_area, pending),
        Overlay::ConfirmOffDelete(confirm) => {
            devices::render_off_delete_confirm(frame, content_area, confirm);
        }
        Overlay::CreateSwap(modal) => create_swap::render(frame, content_area, modal),
        Overlay::ProcessDetail { pid, confirm_kill } => {
            process_detail::render(frame, state, *pid, *confirm_kill);
        }
        Overlay::Help { scroll } => help_overlay::render(frame, state.active_tab, *scroll),
        Overlay::Explain(target) => explain::render(frame, state, target),
    }
}

const TAB_BAR_HEIGHT: u16 = 3;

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
    ];

    let selected = match state.active_tab {
        Tab::Overview => 0,
        Tab::Processes => 1,
        Tab::Devices => 2,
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
    use crate::app::test_helpers::{make_caps, make_device, make_process, make_snapshot};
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
        CreateSwapForm,
        CreateSwapFormWithCompletions,
        CreateSwapProgressWithError,
        CreateSwapActivateOnly,
        ProcessDetail,
        ProcessDetailConfirmingKill,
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
            Scenario::Help => Overlay::Help { scroll: 0 },
            Scenario::HelpScrolledToTheEnd => Overlay::Help {
                scroll: crate::help::line_count(Tab::Overview) - 1,
            },
            Scenario::ExplainProcess => Overlay::Explain(ExplainTarget::Process { pid: 42 }),
            Scenario::ExplainEndedProcess => Overlay::Explain(ExplainTarget::Process { pid: 9999 }),
            Scenario::ExplainDevice => Overlay::Explain(ExplainTarget::Device {
                path: "/dev/sda2".into(),
            }),
            Scenario::ExplainGoneDevice => Overlay::Explain(ExplainTarget::Device {
                path: "/dev/gone".into(),
            }),
            Scenario::ExplainRam => Overlay::Explain(ExplainTarget::Panel(OverviewPanel::Ram)),
            Scenario::ExplainSwap => Overlay::Explain(ExplainTarget::Panel(OverviewPanel::Swap)),
            Scenario::ExplainVerdict => {
                Overlay::Explain(ExplainTarget::Panel(OverviewPanel::Verdict))
            }
            Scenario::ExplainPressure => {
                Overlay::Explain(ExplainTarget::Panel(OverviewPanel::Pressure))
            }
            Scenario::ExplainActivity => {
                Overlay::Explain(ExplainTarget::Panel(OverviewPanel::Activity))
            }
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
        #[values(Tab::Overview, Tab::Processes, Tab::Devices)] tab: Tab,
        #[values(
            Scenario::NoOverlay,
            Scenario::Filter,
            Scenario::ConfirmDeviceOp,
            Scenario::ConfirmOffDelete,
            Scenario::CreateSwapForm,
            Scenario::CreateSwapFormWithCompletions,
            Scenario::CreateSwapProgressWithError,
            Scenario::CreateSwapActivateOnly,
            Scenario::ProcessDetail,
            Scenario::ProcessDetailConfirmingKill,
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
            Scenario::ExplainActivity
        )]
        scenario: Scenario,
        #[values((120, 40), (40, 8), (1, 1))] size: (u16, u16),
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
        let mut state = state_on(tab, Scenario::NoOverlay);
        let averages = |avg10| PressureAverages {
            avg10,
            avg60: avg10 / 2.0,
            avg300: avg10 / 4.0,
        };
        for second in 0..4_u64 {
            let mut snapshot = make_snapshot();
            snapshot.timestamp = state.start_time + std::time::Duration::from_secs(second);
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

        let (_, psi_title) = line_with(&lines, "Pressure (PSI)");
        assert!(psi_title.contains("Swap activity"), "{psi_title}");
        let (_, some_row) = line_with(&lines, "some ");
        assert!(
            some_row.contains("18.4%")
                && some_row.contains("60s 9.2%")
                && some_row.contains("5m 4.6%"),
            "{some_row}"
        );
        assert!(
            some_row.contains("in") && some_row.contains("1.2k pg/s"),
            "{some_row}"
        );
        let (_, full_row) = line_with(&lines, "full ");
        assert!(
            full_row.contains("6.1%") && full_row.contains("340 pg/s"),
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
        assert!(
            text.contains("zswap: on · compressor lz4 · pool 412 MiB of max 20% RAM · holds 1 GiB"),
            "{text}"
        );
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
        assert!(!text.contains("Holds"), "{text}");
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
    fn help_scrolls_to_the_glossary_and_stops_on_the_last_row() {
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
        assert!(end.contains("holds still cost some RAM."), "{end}");
    }

    #[test]
    fn the_glossary_is_cut_by_the_size_of_the_terminal_but_scrolling_reaches_it() {
        let mut state = state_on(Tab::Processes, Scenario::Help);
        let small = text_lines(&state, 80, 24).join("\n");
        assert!(!small.contains("OOM score"), "{small}");

        state.overlay = Overlay::Help {
            scroll: crate::help::line_count(Tab::Processes) - 8,
        };
        let scrolled = text_lines(&state, 80, 24).join("\n");
        assert!(scrolled.contains("OOM score"), "{scrolled}");
    }

    fn state_with_zram_overflow() -> AppState {
        let mut state = state_on(Tab::Devices, Scenario::NoOverlay);
        let mut snapshot = make_snapshot();
        let mut zram = make_device("/dev/zram0");
        zram.kind = SwapKind::Zram;
        zram.priority = 100;
        zram.used = zram.total;
        zram.compressed = Some(CompressedSwap {
            original: 6 * 1024 * 1024 * 1024,
            ram_used: 1_900 * 1024 * 1024,
            disksize: None,
            algorithm: None,
            incompressible: None,
        });
        snapshot.devices = vec![zram, make_device("/dev/nvme0n1p1")];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.overlay = Overlay::Explain(ExplainTarget::Device {
            path: "/dev/zram0".into(),
        });
        state
    }

    #[test]
    fn explaining_a_full_zram_shows_the_meaning_the_concern_and_the_source() {
        let state = state_with_zram_overflow();

        for (width, height) in [(120, 40), (80, 24)] {
            let text = text_lines(&state, width, height).join("\n");

            assert!(text.contains("/dev/zram0"), "{text}");
            assert!(text.contains("Compressed swap in RAM"), "{text}");
            assert!(
                text.contains("It is full, so the kernel now swaps to"),
                "{text}"
            );
            assert!(text.contains("Source: /sys/block/zram0/mm_stat"), "{text}");
        }
    }

    #[test]
    fn the_concern_of_an_explanation_is_marked_by_its_level() {
        let state = state_with_zram_overflow();

        let terminal = draw(&state, 120, 40);

        let (foreground, _, _) = style_of(terminal.backend().buffer(), "\u{25b2} It is full");
        assert_eq!(foreground, Color::Yellow);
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

        let text = text_lines(&state, 120, 40).join("\n");

        assert!(text.contains(title), "{text}");
        assert!(text.contains("Source:"), "{text}");
        assert!(
            text.replace(['\n', '\u{2502}'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(source),
            "{text}"
        );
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
        let marker = "\u{25b8}";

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
}
