use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::actions::{Action, DeviceOpKind, DeviceOpRequest, SortColumn};
use crate::app::{AppState, ConfirmOffDelete, Overlay, Tab};
use crate::create_swap::{CreateSwapField, CreateSwapMode, CreationOutcome};
use crate::platform::SwapKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateSwapModeKind {
    Form,
    Progress(CreationOutcome),
    ConfirmActivateOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapActivity {
    Active,
    Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedDevice {
    pub activity: SwapActivity,
    pub is_file: bool,
}

impl SelectedDevice {
    fn is_active(self) -> bool {
        self.activity == SwapActivity::Active
    }
}

pub struct DeviceContext {
    pub selected: Option<SelectedDevice>,
}

pub struct CreateSwapContext {
    pub mode: CreateSwapModeKind,
    pub focused_field: Option<CreateSwapField>,
    pub path_value: String,
    pub completions_showing: bool,
}

/// What the open overlay needs to resolve keys, mirroring `app::Overlay` without its UI state.
pub enum OverlayContext {
    None,
    Filter,
    ConfirmDeviceOp(DeviceOpRequest),
    ConfirmOffDelete(ConfirmOffDelete),
    CreateSwap(CreateSwapContext),
    ProcessDetail { pid: u32, confirm_kill: bool },
    Help,
    Explain,
    TuningEdit,
}

pub struct KeyContext {
    pub active_tab: Tab,
    pub sort_column: SortColumn,
    pub is_root: bool,
    pub device: DeviceContext,
    pub overlay: OverlayContext,
}

impl KeyContext {
    pub fn from_state(state: &AppState) -> Self {
        let device = DeviceContext {
            selected: state
                .devices
                .get(state.selected_device)
                .map(|device| SelectedDevice {
                    activity: if device.active {
                        SwapActivity::Active
                    } else {
                        SwapActivity::Inactive
                    },
                    is_file: device.kind == SwapKind::File,
                }),
        };

        let overlay = match &state.overlay {
            Overlay::None => OverlayContext::None,
            Overlay::Filter => OverlayContext::Filter,
            Overlay::ConfirmDeviceOp(pending) => OverlayContext::ConfirmDeviceOp(pending.clone()),
            Overlay::ConfirmOffDelete(confirm) => OverlayContext::ConfirmOffDelete(confirm.clone()),
            Overlay::CreateSwap(modal) => {
                let (mode, focused_field) = match &modal.mode {
                    CreateSwapMode::Form { focused_field } => {
                        (CreateSwapModeKind::Form, Some(*focused_field))
                    }
                    CreateSwapMode::Progress { steps, .. } => (
                        CreateSwapModeKind::Progress(CreationOutcome::of(steps)),
                        None,
                    ),
                    CreateSwapMode::ConfirmActivateOnly { .. } => {
                        (CreateSwapModeKind::ConfirmActivateOnly, None)
                    }
                };
                OverlayContext::CreateSwap(CreateSwapContext {
                    mode,
                    focused_field,
                    path_value: modal.path_input.value().to_string(),
                    completions_showing: !modal.completions.is_empty(),
                })
            }
            Overlay::ProcessDetail { pid, confirm_kill } => OverlayContext::ProcessDetail {
                pid: *pid,
                confirm_kill: *confirm_kill,
            },
            Overlay::Help { .. } => OverlayContext::Help,
            Overlay::Explain { .. } => OverlayContext::Explain,
            Overlay::TuningEdit(_) => OverlayContext::TuningEdit,
        };

        Self {
            active_tab: state.active_tab,
            sort_column: state.sort_column,
            is_root: state.is_root,
            device,
            overlay,
        }
    }
}

/// Every overlay owns the keyboard; Ctrl+C quits from anywhere except a running creation,
/// which must not be abandoned halfway.
pub fn resolve_key(key: KeyEvent, key_context: &KeyContext) -> Option<Action> {
    let creating_swap = matches!(
        &key_context.overlay,
        OverlayContext::CreateSwap(CreateSwapContext {
            mode: CreateSwapModeKind::Progress(CreationOutcome::Running),
            ..
        })
    );
    if key.code == KeyCode::Char('c')
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && !creating_swap
    {
        return Some(Action::Quit);
    }

    match &key_context.overlay {
        OverlayContext::None => resolve_screen_key(key, key_context),
        OverlayContext::Filter => filter_key(key.code),
        OverlayContext::ConfirmDeviceOp(pending) => confirm_device_op_key(key.code, pending),
        OverlayContext::ConfirmOffDelete(confirm) => confirm_off_delete_key(key.code, confirm),
        OverlayContext::CreateSwap(create_swap) => handle_create_swap_key(key, create_swap),
        OverlayContext::ProcessDetail { pid, confirm_kill } => {
            process_detail_key(key.code, *pid, *confirm_kill)
        }
        OverlayContext::Help => help_key(key.code),
        OverlayContext::Explain => explain_key(key.code),
        OverlayContext::TuningEdit => tuning_edit_key(key.code),
    }
}

fn resolve_screen_key(key: KeyEvent, key_context: &KeyContext) -> Option<Action> {
    match key.code {
        KeyCode::Char('q') | KeyCode::Char('Q') => return Some(Action::Quit),
        KeyCode::Tab => return Some(Action::NextTab),
        KeyCode::BackTab => return Some(Action::PrevTab),
        KeyCode::Char('1') => return Some(Action::SelectTab(Tab::Overview)),
        KeyCode::Char('2') => return Some(Action::SelectTab(Tab::Processes)),
        KeyCode::Char('3') => return Some(Action::SelectTab(Tab::Devices)),
        KeyCode::Char('?') => return Some(Action::OpenHelp),
        KeyCode::Char('4') => return Some(Action::SelectTab(Tab::Tuning)),
        _ => {}
    }

    match key_context.active_tab {
        Tab::Overview => match key.code {
            KeyCode::Char('j') | KeyCode::Down => Some(Action::OverviewPanelDown),
            KeyCode::Char('k') | KeyCode::Up => Some(Action::OverviewPanelUp),
            KeyCode::Char('i') => Some(Action::ExplainSelected),
            _ => None,
        },
        Tab::Processes => match key.code {
            KeyCode::Char('j') | KeyCode::Down => Some(Action::NavigateDown),
            KeyCode::Char('k') | KeyCode::Up => Some(Action::NavigateUp),
            KeyCode::Char('s') => Some(Action::SortBy(next_sort_column(key_context.sort_column))),
            KeyCode::Char('g') => Some(Action::CycleProcessGrouping),
            KeyCode::Char('/') => Some(Action::EnterFilterMode),
            KeyCode::Right => Some(Action::ExpandSelectedGroup),
            KeyCode::Left => Some(Action::CollapseSelectedGroup),
            KeyCode::Enter => Some(Action::OpenSelectedProcessDetail),
            KeyCode::Char('i') => Some(Action::ExplainSelected),
            _ => None,
        },
        Tab::Devices => handle_devices_key(key.code, &key_context.device, key_context.is_root),
        Tab::Tuning => handle_tuning_key(key.code, key_context.is_root),
    }
}

fn handle_tuning_key(code: KeyCode, is_root: bool) -> Option<Action> {
    let edit_action = match code {
        KeyCode::Char('j') | KeyCode::Down => return Some(Action::TuningDown),
        KeyCode::Char('k') | KeyCode::Up => return Some(Action::TuningUp),
        KeyCode::Char('i') => return Some(Action::ExplainSelected),
        KeyCode::Enter => Action::TuningStartEdit,
        KeyCode::Char('s') => Action::TuningPersist,
        KeyCode::Char('u') => Action::TuningUndo,
        _ => return None,
    };
    Some(if is_root {
        edit_action
    } else {
        Action::SetError(REQUIRES_ROOT.to_string())
    })
}

fn tuning_edit_key(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Esc => Some(Action::TuningEditCancel),
        KeyCode::Enter => Some(Action::TuningEditSubmit),
        KeyCode::Backspace => Some(Action::TuningEditBackspace),
        KeyCode::Char(character) if character.is_ascii_digit() || character == '-' => {
            Some(Action::TuningEditChar(character))
        }
        _ => None,
    }
}

fn filter_key(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Esc | KeyCode::Enter => Some(Action::ExitFilterMode),
        KeyCode::Backspace => Some(Action::FilterBackspace),
        KeyCode::Char(character) => Some(Action::FilterChar(character)),
        _ => None,
    }
}

fn help_key(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Esc | KeyCode::Char('?' | 'q') => Some(Action::CloseHelp),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::HelpScroll(1)),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::HelpScroll(-1)),
        KeyCode::PageDown => Some(Action::HelpScroll(crate::help::PAGE_ROWS)),
        KeyCode::PageUp => Some(Action::HelpScroll(-crate::help::PAGE_ROWS)),
        _ => None,
    }
}

fn explain_key(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Esc | KeyCode::Char('i' | 'q') => Some(Action::CloseExplain),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::ExplainScroll(1)),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::ExplainScroll(-1)),
        KeyCode::PageDown => Some(Action::ExplainScroll(crate::help::PAGE_ROWS)),
        KeyCode::PageUp => Some(Action::ExplainScroll(-crate::help::PAGE_ROWS)),
        _ => None,
    }
}

fn process_detail_key(code: KeyCode, pid: u32, confirm_kill: bool) -> Option<Action> {
    match code {
        KeyCode::Esc | KeyCode::Char('n') if confirm_kill => Some(Action::CancelKillProcess),
        KeyCode::Esc | KeyCode::Char('q') => Some(Action::CloseProcessDetail),
        KeyCode::Char('k') if !confirm_kill => Some(Action::ConfirmKillProcess),
        KeyCode::Char('y') if confirm_kill => Some(Action::KillProcess { pid }),
        _ => None,
    }
}

fn confirm_off_delete_key(code: KeyCode, confirm: &ConfirmOffDelete) -> Option<Action> {
    match code {
        KeyCode::Char(' ') => Some(Action::ToggleConfirmDeleteFile),
        KeyCode::Char('f') if confirm.delete_file && confirm.fstab_line.is_some() => {
            Some(Action::ToggleConfirmRemoveFstabLine)
        }
        KeyCode::Char('c') | KeyCode::Enter => {
            let remove_fstab_line = confirm.fstab_line.is_some() && confirm.remove_fstab_line;
            let kind = match (confirm.delete_file, confirm.active, remove_fstab_line) {
                (false, false, _) => return Some(Action::CancelConfirmOffDelete),
                (false, true, _) => DeviceOpKind::Off,
                (true, false, false) => DeviceOpKind::DeleteOnly,
                (true, false, true) => DeviceOpKind::DeleteAndRemoveFstab,
                (true, true, false) => DeviceOpKind::OffAndDelete,
                (true, true, true) => DeviceOpKind::OffDeleteAndRemoveFstab,
            };
            Some(Action::ExecuteDeviceOp(DeviceOpRequest {
                path: confirm.path.clone(),
                kind,
                priority: None,
            }))
        }
        KeyCode::Esc => Some(Action::CancelConfirmOffDelete),
        _ => None,
    }
}

fn confirm_device_op_key(code: KeyCode, pending: &DeviceOpRequest) -> Option<Action> {
    match code {
        KeyCode::Char('c') | KeyCode::Enter => Some(Action::ExecuteDeviceOp(pending.clone())),
        KeyCode::Esc => Some(Action::CancelConfirm),
        _ => None,
    }
}

const REQUIRES_ROOT: &str = "Requires root — run: sudo swaptop";

fn handle_devices_key(code: KeyCode, device: &DeviceContext, is_root: bool) -> Option<Action> {
    let requires_root = || Some(Action::SetError(REQUIRES_ROOT.to_string()));
    match code {
        KeyCode::Char('j') | KeyCode::Down => Some(Action::DeviceDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::DeviceUp),
        KeyCode::Char('r') if device.selected.is_some() => {
            if !is_root {
                requires_root()
            } else if device.selected.is_some_and(SelectedDevice::is_active) {
                Some(Action::RequestConfirm(DeviceOpKind::Reset))
            } else {
                Some(Action::SetError(
                    "Swap is not active — activate it first".to_string(),
                ))
            }
        }
        KeyCode::Char('a') if device.selected.is_some() => {
            if !is_root {
                requires_root()
            } else if device.selected.is_some_and(SelectedDevice::is_active) {
                Some(Action::SetError("Swap is already active".to_string()))
            } else {
                Some(Action::RequestConfirm(DeviceOpKind::On))
            }
        }
        KeyCode::Char('d') if device.selected.is_some() => {
            if !is_root {
                requires_root()
            } else if device.selected.is_some_and(|selected| selected.is_file) {
                Some(Action::RequestConfirmOffDelete)
            } else {
                Some(Action::RequestConfirm(DeviceOpKind::Off))
            }
        }
        KeyCode::Char('b') if device.selected.is_some() => {
            if is_root {
                Some(Action::RequestBootEntry)
            } else {
                requires_root()
            }
        }
        KeyCode::Char('n') => {
            if is_root {
                Some(Action::OpenCreateSwap)
            } else {
                requires_root()
            }
        }
        KeyCode::Char('i') => Some(Action::ExplainSelected),
        _ => None,
    }
}

fn handle_create_swap_key(key: KeyEvent, create_swap: &CreateSwapContext) -> Option<Action> {
    match create_swap.mode {
        CreateSwapModeKind::Form => {
            let focused = create_swap.focused_field?;

            if create_swap.completions_showing {
                return match key.code {
                    KeyCode::Down | KeyCode::Tab => Some(Action::CreateSwapCompletionMove(1)),
                    KeyCode::Up => Some(Action::CreateSwapCompletionMove(-1)),
                    KeyCode::Enter => Some(Action::CreateSwapApplyCompletion),
                    KeyCode::Esc => Some(Action::CreateSwapClearCompletions),
                    _ => handle_form_key(key, focused).or(Some(Action::CreateSwapClearCompletions)),
                };
            }

            if key.code == KeyCode::Tab && focused == CreateSwapField::Path {
                return Some(Action::RequestPathCompletions(
                    create_swap.path_value.clone(),
                ));
            }

            handle_form_key(key, focused)
        }
        CreateSwapModeKind::Progress(outcome) => match (key.code, outcome) {
            (KeyCode::Esc, CreationOutcome::Failed) => Some(Action::CreateSwapReturnToForm),
            (KeyCode::Esc, CreationOutcome::Succeeded) => Some(Action::CloseCreateSwap),
            _ => None,
        },
        CreateSwapModeKind::ConfirmActivateOnly => match key.code {
            KeyCode::Char('c') | KeyCode::Enter => Some(Action::CreateSwapSubmit),
            KeyCode::Esc => Some(Action::CloseCreateSwap),
            _ => None,
        },
    }
}

fn handle_form_key(key: KeyEvent, focused: CreateSwapField) -> Option<Action> {
    match key.code {
        KeyCode::Esc => Some(Action::CloseCreateSwap),
        KeyCode::Up | KeyCode::Char('k') if !focused.is_text_input() => {
            Some(Action::CreateSwapFocusField(focused.prev()))
        }
        KeyCode::Down | KeyCode::Char('j') if !focused.is_text_input() => {
            Some(Action::CreateSwapFocusField(focused.next()))
        }
        KeyCode::Up => Some(Action::CreateSwapFocusField(focused.prev())),
        KeyCode::Down => Some(Action::CreateSwapFocusField(focused.next())),
        KeyCode::Char(' ') if focused == CreateSwapField::SizeUnit => {
            Some(Action::CreateSwapToggleUnit)
        }
        KeyCode::Char(' ') if focused == CreateSwapField::ActivateAfter => {
            Some(Action::CreateSwapToggleActivate)
        }
        KeyCode::Char(' ') if focused == CreateSwapField::OnBoot => {
            Some(Action::CreateSwapToggleOnBoot)
        }
        KeyCode::Enter if focused == CreateSwapField::Submit => Some(Action::CreateSwapSubmit),
        _ if focused.is_text_input() => Some(Action::CreateSwapInputEvent(
            crossterm::event::Event::Key(key),
        )),
        _ => None,
    }
}

pub fn next_sort_column(current: SortColumn) -> SortColumn {
    match current {
        SortColumn::Swap => SortColumn::SwapRate,
        SortColumn::SwapRate => SortColumn::Cpu,
        SortColumn::Cpu => SortColumn::Pid,
        SortColumn::Pid => SortColumn::Name,
        SortColumn::Name => SortColumn::User,
        SortColumn::User => SortColumn::Rss,
        SortColumn::Rss => SortColumn::Swap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(character: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL)
    }

    fn no_device() -> DeviceContext {
        DeviceContext { selected: None }
    }

    fn context(tab: Tab, overlay: OverlayContext) -> KeyContext {
        KeyContext {
            active_tab: tab,
            sort_column: SortColumn::Swap,
            is_root: false,
            device: no_device(),
            overlay,
        }
    }

    fn resolve_key_in_tab(key_event: KeyEvent, tab: Tab, filter: bool) -> Option<Action> {
        let overlay = if filter {
            OverlayContext::Filter
        } else {
            OverlayContext::None
        };
        resolve_key(key_event, &context(tab, overlay))
    }

    #[test]
    fn sort_column_cycles_through_all_columns() {
        assert_eq!(next_sort_column(SortColumn::Swap), SortColumn::SwapRate);
        assert_eq!(next_sort_column(SortColumn::SwapRate), SortColumn::Cpu);
        assert_eq!(next_sort_column(SortColumn::Cpu), SortColumn::Pid);
        assert_eq!(next_sort_column(SortColumn::Pid), SortColumn::Name);
        assert_eq!(next_sort_column(SortColumn::Name), SortColumn::User);
        assert_eq!(next_sort_column(SortColumn::User), SortColumn::Rss);
        assert_eq!(next_sort_column(SortColumn::Rss), SortColumn::Swap);
    }

    #[rstest::rstest]
    #[case::group(KeyCode::Char('g'), Action::CycleProcessGrouping)]
    #[case::expand(KeyCode::Right, Action::ExpandSelectedGroup)]
    #[case::collapse(KeyCode::Left, Action::CollapseSelectedGroup)]
    #[case::enter(KeyCode::Enter, Action::OpenSelectedProcessDetail)]
    fn processes_tab_keys_for_groups(#[case] code: KeyCode, #[case] expected: Action) {
        let action = resolve_key_in_tab(key(code), Tab::Processes, false);
        assert_eq!(format!("{action:?}"), format!("{:?}", Some(expected)));
    }

    #[test]
    fn filter_mode_captures_printable_chars() {
        let action = resolve_key_in_tab(key(KeyCode::Char('a')), Tab::Processes, true);
        assert!(matches!(action, Some(Action::FilterChar('a'))));
    }

    #[test]
    fn filter_mode_esc_exits() {
        let action = resolve_key_in_tab(key(KeyCode::Esc), Tab::Processes, true);
        assert!(matches!(action, Some(Action::ExitFilterMode)));
    }

    #[test]
    fn filter_mode_enter_exits() {
        let action = resolve_key_in_tab(key(KeyCode::Enter), Tab::Processes, true);
        assert!(matches!(action, Some(Action::ExitFilterMode)));
    }

    #[test]
    fn filter_mode_backspace_deletes() {
        let action = resolve_key_in_tab(key(KeyCode::Backspace), Tab::Processes, true);
        assert!(matches!(action, Some(Action::FilterBackspace)));
    }

    #[test]
    fn global_quit_keys_work_from_any_tab() {
        for tab in [Tab::Overview, Tab::Processes, Tab::Devices, Tab::Tuning] {
            let quit = resolve_key_in_tab(key(KeyCode::Char('q')), tab, false);
            assert!(
                matches!(quit, Some(Action::Quit)),
                "q should quit from {tab:?}"
            );

            let ctrl_c = resolve_key_in_tab(ctrl('c'), tab, false);
            assert!(
                matches!(ctrl_c, Some(Action::Quit)),
                "Ctrl+C should quit from {tab:?}"
            );
        }
    }

    #[test]
    fn tab_keys_cycle_correctly() {
        let forward = resolve_key_in_tab(key(KeyCode::Tab), Tab::Overview, false);
        assert!(matches!(forward, Some(Action::NextTab)));
        let back = resolve_key_in_tab(key(KeyCode::BackTab), Tab::Overview, false);
        assert!(matches!(back, Some(Action::PrevTab)));
    }

    #[rstest::rstest]
    #[case::overview('1', Tab::Overview)]
    #[case::processes('2', Tab::Processes)]
    #[case::devices('3', Tab::Devices)]
    #[case::tuning('4', Tab::Tuning)]
    fn number_keys_select_tabs(#[case] digit: char, #[case] expected: Tab) {
        let action = resolve_key_in_tab(key(KeyCode::Char(digit)), Tab::Overview, false);
        assert!(matches!(action, Some(Action::SelectTab(selected)) if selected == expected));
    }

    #[test]
    fn digits_beyond_the_last_tab_select_nothing() {
        let action = resolve_key_in_tab(key(KeyCode::Char('5')), Tab::Overview, false);
        assert!(action.is_none());
    }

    #[test]
    fn process_tab_keys_only_fire_on_process_tab() {
        let down = resolve_key_in_tab(key(KeyCode::Char('j')), Tab::Processes, false);
        assert!(matches!(down, Some(Action::NavigateDown)));
        let up = resolve_key_in_tab(key(KeyCode::Char('k')), Tab::Processes, false);
        assert!(matches!(up, Some(Action::NavigateUp)));
        let on_processes = resolve_key_in_tab(key(KeyCode::Char('s')), Tab::Processes, false);
        assert!(matches!(on_processes, Some(Action::SortBy(_))));
        let on_overview = resolve_key_in_tab(key(KeyCode::Char('s')), Tab::Overview, false);
        assert!(on_overview.is_none());
    }

    #[rstest::rstest]
    #[case::down_letter(KeyCode::Char('j'), "HelpScroll(1)")]
    #[case::down_arrow(KeyCode::Down, "HelpScroll(1)")]
    #[case::up_letter(KeyCode::Char('k'), "HelpScroll(-1)")]
    #[case::up_arrow(KeyCode::Up, "HelpScroll(-1)")]
    #[case::page_down(KeyCode::PageDown, "HelpScroll(10)")]
    #[case::page_up(KeyCode::PageUp, "HelpScroll(-10)")]
    #[case::escape(KeyCode::Esc, "CloseHelp")]
    #[case::question_mark(KeyCode::Char('?'), "CloseHelp")]
    #[case::q(KeyCode::Char('q'), "CloseHelp")]
    fn the_help_keys_scroll_and_close(#[case] code: KeyCode, #[case] expected: &str) {
        let action = resolve_key(key(code), &context(Tab::Overview, OverlayContext::Help));
        assert_eq!(format!("{action:?}"), format!("Some({expected})"));
    }

    #[rstest::rstest]
    #[case::down_letter(KeyCode::Char('j'), "ExplainScroll(1)")]
    #[case::down_arrow(KeyCode::Down, "ExplainScroll(1)")]
    #[case::up_letter(KeyCode::Char('k'), "ExplainScroll(-1)")]
    #[case::up_arrow(KeyCode::Up, "ExplainScroll(-1)")]
    #[case::page_down(KeyCode::PageDown, "ExplainScroll(10)")]
    #[case::page_up(KeyCode::PageUp, "ExplainScroll(-10)")]
    #[case::escape(KeyCode::Esc, "CloseExplain")]
    #[case::i(KeyCode::Char('i'), "CloseExplain")]
    #[case::q(KeyCode::Char('q'), "CloseExplain")]
    fn the_explanation_keys_scroll_and_close(#[case] code: KeyCode, #[case] expected: &str) {
        let action = resolve_key(key(code), &context(Tab::Overview, OverlayContext::Explain));
        assert_eq!(format!("{action:?}"), format!("Some({expected})"));
    }

    #[rstest::rstest]
    #[case::down(KeyCode::Char('j'), "OverviewPanelDown")]
    #[case::down_arrow(KeyCode::Down, "OverviewPanelDown")]
    #[case::up(KeyCode::Char('k'), "OverviewPanelUp")]
    #[case::up_arrow(KeyCode::Up, "OverviewPanelUp")]
    #[case::explain(KeyCode::Char('i'), "ExplainSelected")]
    #[case::help(KeyCode::Char('?'), "OpenHelp")]
    fn the_overview_keys_move_the_focus_and_open_the_popovers(
        #[case] code: KeyCode,
        #[case] expected: &str,
    ) {
        let action = resolve_key_in_tab(key(code), Tab::Overview, false);
        assert_eq!(format!("{action:?}"), format!("Some({expected})"));
    }

    #[test]
    fn slash_enters_filter_mode_on_processes() {
        let action = resolve_key_in_tab(key(KeyCode::Char('/')), Tab::Processes, false);
        assert!(matches!(action, Some(Action::EnterFilterMode)));
    }

    fn snapshot_with_devices(device_paths: &[&str]) -> crate::platform::MemSnapshot {
        crate::platform::MemSnapshot {
            devices: device_paths
                .iter()
                .map(|path| crate::app::test_helpers::make_device(path))
                .collect(),
            ..crate::app::test_helpers::make_snapshot()
        }
    }

    #[test]
    fn confirming_after_device_list_reorders_executes_on_original_path() {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), false);
        state.active_tab = Tab::Devices;
        state.handle_action(Action::UpdateSnapshot(snapshot_with_devices(&[
            "/dev/sda2",
            "/swapfile",
        ])));
        state.selected_device = 0;
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Off));

        state.handle_action(Action::UpdateSnapshot(snapshot_with_devices(&[
            "/swapfile",
            "/dev/sda2",
        ])));
        let action = resolve_key(key(KeyCode::Enter), &KeyContext::from_state(&state));

        assert!(
            matches!(
                action,
                Some(Action::ExecuteDeviceOp(DeviceOpRequest { ref path, ref kind, .. }))
                    if path == std::path::Path::new("/dev/sda2") && *kind == DeviceOpKind::Off
            ),
            "expected ExecuteDeviceOp on /dev/sda2, got {action:?}"
        );
    }

    #[test]
    fn confirming_reset_forwards_the_priority_of_the_requested_device() {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), false);
        state.active_tab = Tab::Devices;
        let mut snapshot = snapshot_with_devices(&["/dev/sda2"]);
        snapshot.devices[0].priority = 100;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Reset));

        let action = resolve_key(key(KeyCode::Enter), &KeyContext::from_state(&state));

        assert!(
            matches!(
                action,
                Some(Action::ExecuteDeviceOp(DeviceOpRequest {
                    priority: Some(100),
                    ..
                }))
            ),
            "expected ExecuteDeviceOp with priority 100, got {action:?}"
        );
    }

    #[test]
    fn confirming_after_device_disappears_still_targets_requested_path() {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), false);
        state.active_tab = Tab::Devices;
        state.handle_action(Action::UpdateSnapshot(snapshot_with_devices(&[
            "/dev/sda2",
        ])));
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Reset));

        state.handle_action(Action::UpdateSnapshot(snapshot_with_devices(&[])));
        let action = resolve_key(key(KeyCode::Char('c')), &KeyContext::from_state(&state));

        assert!(
            matches!(
                action,
                Some(Action::ExecuteDeviceOp(DeviceOpRequest { ref path, .. }))
                    if path == std::path::Path::new("/dev/sda2")
            ),
            "expected ExecuteDeviceOp on /dev/sda2, got {action:?}"
        );
    }

    fn devices_tab_with_one_device(is_root: bool) -> AppState {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), is_root);
        state.active_tab = Tab::Devices;
        let mut snapshot = snapshot_with_devices(&["/dev/sda2"]);
        snapshot.devices[0].active = false;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state
    }

    #[test]
    fn root_can_ask_to_activate_the_selected_device() {
        let state = devices_tab_with_one_device(true);
        let action = resolve_key(key(KeyCode::Char('a')), &KeyContext::from_state(&state));
        assert!(
            matches!(action, Some(Action::RequestConfirm(DeviceOpKind::On))),
            "got {action:?}"
        );
    }

    fn root_on_selected_device(active: bool, kind: SwapKind, key_char: char) -> Option<Action> {
        let mut state = devices_tab_with_one_device(true);
        state.devices[0].active = active;
        state.devices[0].kind = kind;
        resolve_key(
            key(KeyCode::Char(key_char)),
            &KeyContext::from_state(&state),
        )
    }

    #[test]
    fn reset_is_offered_only_for_an_active_device() {
        let active = root_on_selected_device(true, SwapKind::Partition, 'r');
        let inactive = root_on_selected_device(false, SwapKind::Partition, 'r');

        assert!(matches!(
            active,
            Some(Action::RequestConfirm(DeviceOpKind::Reset))
        ));
        assert!(
            matches!(&inactive, Some(Action::SetError(message)) if message == "Swap is not active — activate it first")
        );
    }

    #[test]
    fn activating_an_active_device_is_refused() {
        let action = root_on_selected_device(true, SwapKind::Partition, 'a');

        assert!(
            matches!(&action, Some(Action::SetError(message)) if message == "Swap is already active")
        );
    }

    #[test]
    fn deactivating_a_swap_file_asks_whether_to_delete_it() {
        let file = root_on_selected_device(true, SwapKind::File, 'd');
        let partition = root_on_selected_device(true, SwapKind::Partition, 'd');

        assert!(matches!(file, Some(Action::RequestConfirmOffDelete)));
        assert!(matches!(
            partition,
            Some(Action::RequestConfirm(DeviceOpKind::Off))
        ));
    }

    #[test]
    fn device_keys_do_nothing_without_devices() {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), true);
        state.active_tab = Tab::Devices;

        for key_char in ['r', 'a', 'd'] {
            let action = resolve_key(
                key(KeyCode::Char(key_char)),
                &KeyContext::from_state(&state),
            );
            assert!(action.is_none(), "{key_char}: {action:?}");
        }
    }

    #[test]
    fn non_root_is_told_to_rerun_with_sudo() {
        let state = devices_tab_with_one_device(false);
        let action = resolve_key(key(KeyCode::Char('a')), &KeyContext::from_state(&state));
        assert!(
            matches!(&action, Some(Action::SetError(message)) if message == "Requires root — run: sudo swaptop"),
            "got {action:?}"
        );
    }

    /// Every overlay owns the keyboard: a device confirmation no longer lets `q`, `Tab` or a
    /// digit leave it pending and invisible on another tab. Only Ctrl+C still quits.
    #[rstest::rstest]
    #[case::quit(KeyCode::Char('q'))]
    #[case::next_tab(KeyCode::Tab)]
    #[case::previous_tab(KeyCode::BackTab)]
    #[case::processes_tab(KeyCode::Char('2'))]
    fn device_confirmation_captures_global_keys(#[case] code: KeyCode) {
        let mut state = devices_tab_with_one_device(true);
        state.handle_action(Action::RequestConfirm(DeviceOpKind::On));

        let action = resolve_key(key(code), &KeyContext::from_state(&state));

        assert!(action.is_none(), "got {action:?}");
    }

    #[test]
    fn ctrl_c_still_quits_from_a_device_confirmation() {
        let mut state = devices_tab_with_one_device(true);
        state.handle_action(Action::RequestConfirm(DeviceOpKind::On));

        let action = resolve_key(ctrl('c'), &KeyContext::from_state(&state));

        assert!(matches!(action, Some(Action::Quit)), "got {action:?}");
    }

    fn make_off_delete_key_context(active: bool, delete_file: bool) -> KeyContext {
        context(
            Tab::Devices,
            OverlayContext::ConfirmOffDelete(ConfirmOffDelete {
                path: "/swapfile".into(),
                delete_file,
                active,
                fstab_line: None,
                remove_fstab_line: false,
            }),
        )
    }

    #[test]
    fn off_delete_inactive_delete_true_dispatches_delete_only() {
        let key_context = make_off_delete_key_context(false, true);
        let action = resolve_key(key(KeyCode::Char('c')), &key_context);
        assert!(
            matches!(action, Some(Action::ExecuteDeviceOp(DeviceOpRequest { ref kind, .. })) if *kind == DeviceOpKind::DeleteOnly),
            "expected DeleteOnly, got {action:?}"
        );
    }

    #[test]
    fn off_delete_active_delete_true_dispatches_off_and_delete() {
        let key_context = make_off_delete_key_context(true, true);
        let action = resolve_key(key(KeyCode::Char('c')), &key_context);
        assert!(
            matches!(action, Some(Action::ExecuteDeviceOp(DeviceOpRequest { ref kind, .. })) if *kind == DeviceOpKind::OffAndDelete),
            "expected OffAndDelete, got {action:?}"
        );
    }

    #[test]
    fn off_delete_active_delete_false_dispatches_off() {
        let key_context = make_off_delete_key_context(true, false);
        let action = resolve_key(key(KeyCode::Char('c')), &key_context);
        assert!(
            matches!(action, Some(Action::ExecuteDeviceOp(DeviceOpRequest { ref kind, .. })) if *kind == DeviceOpKind::Off),
            "expected Off, got {action:?}"
        );
    }

    #[test]
    fn off_delete_inactive_delete_false_cancels() {
        let key_context = make_off_delete_key_context(false, false);
        let action = resolve_key(key(KeyCode::Char('c')), &key_context);
        assert!(
            matches!(action, Some(Action::CancelConfirmOffDelete)),
            "expected CancelConfirmOffDelete, got {action:?}"
        );
    }

    fn make_detail_key_context(pid: u32, confirm_kill: bool) -> KeyContext {
        context(
            Tab::Processes,
            OverlayContext::ProcessDetail { pid, confirm_kill },
        )
    }

    #[test]
    fn enter_opens_detail_on_processes_tab() {
        let key_context = context(Tab::Processes, OverlayContext::None);
        let action = resolve_key(key(KeyCode::Enter), &key_context);
        assert!(matches!(action, Some(Action::OpenSelectedProcessDetail)));
    }

    #[test]
    fn esc_closes_detail_when_no_confirm() {
        let key_context = make_detail_key_context(42, false);
        let action = resolve_key(key(KeyCode::Esc), &key_context);
        assert!(matches!(action, Some(Action::CloseProcessDetail)));
    }

    #[test]
    fn esc_cancels_confirm_when_active() {
        let key_context = make_detail_key_context(42, true);
        let action = resolve_key(key(KeyCode::Esc), &key_context);
        assert!(matches!(action, Some(Action::CancelKillProcess)));
    }

    #[test]
    fn ctrl_c_quits_from_detail_modal() {
        let key_context = make_detail_key_context(42, false);
        assert!(matches!(
            resolve_key(ctrl('c'), &key_context),
            Some(Action::Quit)
        ));
    }

    #[test]
    fn ctrl_c_does_not_quit_while_swap_file_is_being_created() {
        let key_context = context(
            Tab::Devices,
            OverlayContext::CreateSwap(CreateSwapContext {
                mode: CreateSwapModeKind::Progress(CreationOutcome::Running),
                focused_field: None,
                path_value: String::new(),
                completions_showing: false,
            }),
        );
        assert!(resolve_key(ctrl('c'), &key_context).is_none());
    }

    fn progress_context(outcome: CreationOutcome) -> KeyContext {
        context(
            Tab::Devices,
            OverlayContext::CreateSwap(CreateSwapContext {
                mode: CreateSwapModeKind::Progress(outcome),
                focused_field: None,
                path_value: String::new(),
                completions_showing: false,
            }),
        )
    }

    #[rstest::rstest]
    #[case::after_success(CreationOutcome::Succeeded)]
    #[case::after_a_failed_step(CreationOutcome::Failed)]
    fn ctrl_c_quits_once_the_creation_has_ended(#[case] outcome: CreationOutcome) {
        assert!(matches!(
            resolve_key(ctrl('c'), &progress_context(outcome)),
            Some(Action::Quit)
        ));
    }

    #[test]
    fn esc_does_not_close_the_wizard_while_the_creation_runs() {
        let action = resolve_key(
            key(KeyCode::Esc),
            &progress_context(CreationOutcome::Running),
        );
        assert!(action.is_none(), "got {action:?}");
    }

    #[test]
    fn esc_closes_the_wizard_after_a_successful_creation() {
        let action = resolve_key(
            key(KeyCode::Esc),
            &progress_context(CreationOutcome::Succeeded),
        );
        assert!(
            matches!(action, Some(Action::CloseCreateSwap)),
            "got {action:?}"
        );
    }

    #[test]
    fn esc_returns_to_the_form_after_a_failed_step() {
        let action = resolve_key(
            key(KeyCode::Esc),
            &progress_context(CreationOutcome::Failed),
        );
        assert!(
            matches!(action, Some(Action::CreateSwapReturnToForm)),
            "got {action:?}"
        );
    }

    fn form_context(focused_field: CreateSwapField, path_value: &str) -> KeyContext {
        context(
            Tab::Devices,
            OverlayContext::CreateSwap(CreateSwapContext {
                mode: CreateSwapModeKind::Form,
                focused_field: Some(focused_field),
                path_value: path_value.to_string(),
                completions_showing: false,
            }),
        )
    }

    #[test]
    fn tab_on_path_field_requests_completions_for_the_typed_path() {
        let key_context = form_context(CreateSwapField::Path, "/var/swa");

        let action = resolve_key(key(KeyCode::Tab), &key_context);

        assert!(
            matches!(&action, Some(Action::RequestPathCompletions(partial)) if partial == "/var/swa"),
            "expected RequestPathCompletions(\"/var/swa\"), got {action:?}"
        );
    }

    #[test]
    fn tab_on_other_fields_does_not_request_completions() {
        let key_context = form_context(CreateSwapField::Size, "/var/swa");

        let action = resolve_key(key(KeyCode::Tab), &key_context);

        assert!(!matches!(action, Some(Action::RequestPathCompletions(_))));
    }

    #[test]
    fn ctrl_c_quits_from_filter_mode() {
        let key_context = context(Tab::Processes, OverlayContext::Filter);
        assert!(matches!(
            resolve_key(ctrl('c'), &key_context),
            Some(Action::Quit)
        ));
    }

    #[test]
    fn q_closes_detail() {
        let key_context = make_detail_key_context(42, false);
        let action = resolve_key(key(KeyCode::Char('q')), &key_context);
        assert!(matches!(action, Some(Action::CloseProcessDetail)));
    }

    #[test]
    fn k_triggers_confirm_kill() {
        let key_context = make_detail_key_context(42, false);
        let action = resolve_key(key(KeyCode::Char('k')), &key_context);
        assert!(matches!(action, Some(Action::ConfirmKillProcess)));
    }

    #[test]
    fn y_confirms_kill_when_confirming() {
        let key_context = make_detail_key_context(42, true);
        let action = resolve_key(key(KeyCode::Char('y')), &key_context);
        assert!(matches!(action, Some(Action::KillProcess { pid: 42 })));
    }

    #[test]
    fn n_cancels_kill_confirm() {
        let key_context = make_detail_key_context(42, true);
        let action = resolve_key(key(KeyCode::Char('n')), &key_context);
        assert!(matches!(action, Some(Action::CancelKillProcess)));
    }

    #[test]
    fn other_keys_ignored_in_detail_mode() {
        let key_context = make_detail_key_context(42, false);
        let action = resolve_key(key(KeyCode::Char('x')), &key_context);
        assert!(action.is_none());
    }

    #[test]
    fn unknown_key_returns_none() {
        let action = resolve_key_in_tab(key(KeyCode::F(5)), Tab::Overview, false);
        assert!(action.is_none());
    }

    fn tuning_key(code: KeyCode, is_root: bool) -> Option<Action> {
        let mut key_context = context(Tab::Tuning, OverlayContext::None);
        key_context.is_root = is_root;
        resolve_key(key(code), &key_context)
    }

    #[rstest::rstest]
    #[case::down_letter(KeyCode::Char('j'), Action::TuningDown)]
    #[case::down_arrow(KeyCode::Down, Action::TuningDown)]
    #[case::up_letter(KeyCode::Char('k'), Action::TuningUp)]
    #[case::up_arrow(KeyCode::Up, Action::TuningUp)]
    fn tuning_navigation_needs_no_root(#[case] code: KeyCode, #[case] expected: Action) {
        for is_root in [false, true] {
            assert_eq!(
                format!("{:?}", tuning_key(code, is_root)),
                format!("{:?}", Some(expected.clone()))
            );
        }
    }

    #[rstest::rstest]
    #[case::edit(KeyCode::Enter, Action::TuningStartEdit)]
    #[case::save(KeyCode::Char('s'), Action::TuningPersist)]
    #[case::undo(KeyCode::Char('u'), Action::TuningUndo)]
    fn tuning_changes_are_refused_without_root_and_pass_with_it(
        #[case] code: KeyCode,
        #[case] expected: Action,
    ) {
        assert!(
            matches!(tuning_key(code, false), Some(Action::SetError(message)) if message == REQUIRES_ROOT)
        );
        assert_eq!(
            format!("{:?}", tuning_key(code, true)),
            format!("{:?}", Some(expected))
        );
    }

    #[test]
    fn tuning_keys_do_not_fire_on_other_tabs() {
        for tab in [Tab::Overview, Tab::Processes, Tab::Devices] {
            for code in [KeyCode::Enter, KeyCode::Char('s'), KeyCode::Char('u')] {
                let action = resolve_key(key(code), &context(tab, OverlayContext::None));
                assert!(
                    !matches!(
                        action,
                        Some(Action::TuningStartEdit | Action::TuningPersist | Action::TuningUndo)
                    ),
                    "{code:?} on {tab:?}"
                );
            }
        }
    }

    #[rstest::rstest]
    #[case::digit(KeyCode::Char('7'), Some(Action::TuningEditChar('7')))]
    #[case::minus(KeyCode::Char('-'), Some(Action::TuningEditChar('-')))]
    #[case::letter(KeyCode::Char('x'), None)]
    #[case::backspace(KeyCode::Backspace, Some(Action::TuningEditBackspace))]
    #[case::enter(KeyCode::Enter, Some(Action::TuningEditSubmit))]
    #[case::escape(KeyCode::Esc, Some(Action::TuningEditCancel))]
    fn the_tuning_editor_takes_digits_and_edit_keys(
        #[case] code: KeyCode,
        #[case] expected: Option<Action>,
    ) {
        let action = resolve_key(key(code), &context(Tab::Tuning, OverlayContext::TuningEdit));
        assert_eq!(format!("{action:?}"), format!("{expected:?}"));
    }

    #[test]
    fn the_tuning_editor_owns_the_tab_keys() {
        let action = resolve_key(
            key(KeyCode::Char('1')),
            &context(Tab::Tuning, OverlayContext::TuningEdit),
        );
        assert!(matches!(action, Some(Action::TuningEditChar('1'))));
        let quit = resolve_key(
            key(KeyCode::Char('q')),
            &context(Tab::Tuning, OverlayContext::TuningEdit),
        );
        assert!(quit.is_none());
    }

    #[test]
    fn b_asks_for_the_boot_entry_of_the_selected_device_as_root() {
        let action = root_on_selected_device(true, SwapKind::File, 'b');

        assert!(
            matches!(action, Some(Action::RequestBootEntry)),
            "{action:?}"
        );
    }

    #[test]
    fn b_without_root_says_so() {
        let state = devices_tab_with_one_device(false);

        let action = resolve_key(key(KeyCode::Char('b')), &KeyContext::from_state(&state));

        assert!(
            matches!(&action, Some(Action::SetError(message)) if message == REQUIRES_ROOT),
            "{action:?}"
        );
    }

    #[test]
    fn b_does_nothing_without_a_device() {
        let mut state = AppState::new(crate::app::test_helpers::make_caps(), true);
        state.active_tab = Tab::Devices;

        assert!(resolve_key(key(KeyCode::Char('b')), &KeyContext::from_state(&state)).is_none());
    }

    #[test]
    fn b_means_nothing_on_the_other_tabs() {
        let action = resolve_key_in_tab(key(KeyCode::Char('b')), Tab::Processes, false);

        assert!(action.is_none());
    }

    fn off_delete_with_fstab_line(active: bool, remove_fstab_line: bool) -> KeyContext {
        context(
            Tab::Devices,
            OverlayContext::ConfirmOffDelete(ConfirmOffDelete {
                path: "/swapfile".into(),
                delete_file: true,
                active,
                fstab_line: Some("/swapfile none swap sw 0 0".into()),
                remove_fstab_line,
            }),
        )
    }

    fn kind_of(action: Option<Action>) -> Option<DeviceOpKind> {
        match action {
            Some(Action::ExecuteDeviceOp(request)) => Some(request.kind),
            _ => None,
        }
    }

    #[rstest::rstest]
    #[case::active_with_line(true, true, DeviceOpKind::OffDeleteAndRemoveFstab)]
    #[case::inactive_with_line(false, true, DeviceOpKind::DeleteAndRemoveFstab)]
    #[case::active_keeping_the_line(true, false, DeviceOpKind::OffAndDelete)]
    #[case::inactive_keeping_the_line(false, false, DeviceOpKind::DeleteOnly)]
    fn deleting_a_listed_file_cleans_fstab_only_when_asked(
        #[case] active: bool,
        #[case] remove_fstab_line: bool,
        #[case] expected: DeviceOpKind,
    ) {
        let key_context = off_delete_with_fstab_line(active, remove_fstab_line);

        let action = resolve_key(key(KeyCode::Char('c')), &key_context);

        assert_eq!(kind_of(action), Some(expected));
    }

    #[test]
    fn a_file_without_a_line_never_cleans_fstab() {
        let mut key_context = make_off_delete_key_context(true, true);
        if let OverlayContext::ConfirmOffDelete(confirm) = &mut key_context.overlay {
            confirm.remove_fstab_line = true;
        }

        let action = resolve_key(key(KeyCode::Char('c')), &key_context);

        assert_eq!(kind_of(action), Some(DeviceOpKind::OffAndDelete));
    }

    #[test]
    fn f_does_nothing_while_the_file_is_not_going_to_be_deleted() {
        let mut key_context = off_delete_with_fstab_line(true, true);
        if let OverlayContext::ConfirmOffDelete(confirm) = &mut key_context.overlay {
            confirm.delete_file = false;
        }

        assert!(resolve_key(key(KeyCode::Char('f')), &key_context).is_none());
    }

    #[test]
    fn f_does_nothing_for_a_file_without_a_line() {
        let key_context = make_off_delete_key_context(true, true);

        assert!(resolve_key(key(KeyCode::Char('f')), &key_context).is_none());
    }

    #[test]
    fn f_toggles_the_fstab_line_in_the_delete_confirmation() {
        let key_context = off_delete_with_fstab_line(true, true);

        let action = resolve_key(key(KeyCode::Char('f')), &key_context);

        assert!(matches!(action, Some(Action::ToggleConfirmRemoveFstabLine)));
    }

    fn wizard_context(focused: CreateSwapField) -> KeyContext {
        context(
            Tab::Devices,
            OverlayContext::CreateSwap(CreateSwapContext {
                mode: CreateSwapModeKind::Form,
                focused_field: Some(focused),
                path_value: String::new(),
                completions_showing: false,
            }),
        )
    }

    #[test]
    fn space_toggles_on_boot_when_it_is_focused() {
        let action = resolve_key(
            key(KeyCode::Char(' ')),
            &wizard_context(CreateSwapField::OnBoot),
        );

        assert!(matches!(action, Some(Action::CreateSwapToggleOnBoot)));
    }

    #[test]
    fn space_on_other_toggles_does_not_reach_on_boot() {
        let action = resolve_key(
            key(KeyCode::Char(' ')),
            &wizard_context(CreateSwapField::ActivateAfter),
        );

        assert!(matches!(action, Some(Action::CreateSwapToggleActivate)));
    }

    #[test]
    fn arrows_walk_through_on_boot() {
        let down = resolve_key(
            key(KeyCode::Down),
            &wizard_context(CreateSwapField::ActivateAfter),
        );
        let up = resolve_key(key(KeyCode::Up), &wizard_context(CreateSwapField::Submit));

        assert!(matches!(
            down,
            Some(Action::CreateSwapFocusField(CreateSwapField::OnBoot))
        ));
        assert!(matches!(
            up,
            Some(Action::CreateSwapFocusField(CreateSwapField::OnBoot))
        ));
    }
}
