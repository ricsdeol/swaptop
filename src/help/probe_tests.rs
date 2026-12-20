//! Presses every key in every scope and compares what `resolve_key` accepts with
//! `KEY_BINDINGS`, both ways: an accepted key without an entry fails (the help would be
//! missing it), and an entry whose key does nothing fails (the help would be lying).
//!
//! A new tab or overlay adds its `Scope` variant, its `probes` arm and its entries; the
//! exhaustive `match` in `probes` makes the compiler ask for it.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{CTRL_C, KEY_BINDINGS, Keys, Scope, bindings};
use crate::actions::{Action, DeviceOpKind, DeviceOpRequest, SortColumn};
use crate::app::{ConfirmOffDelete, Tab};
use crate::create_swap::{CreateSwapField, CreationOutcome};
use crate::input::{
    CreateSwapContext, CreateSwapModeKind, DeviceContext, KeyContext, OverlayContext,
    SelectedDevice, SwapActivity, resolve_key,
};

fn screen(tab: Tab, selected: Option<SelectedDevice>, is_root: bool) -> KeyContext {
    KeyContext {
        active_tab: tab,
        sort_column: SortColumn::Swap,
        is_root,
        device: DeviceContext { selected },
        overlay: OverlayContext::None,
    }
}

fn with_overlay(overlay: OverlayContext) -> KeyContext {
    KeyContext {
        overlay,
        ..screen(Tab::Overview, None, true)
    }
}

fn wizard(mode: CreateSwapModeKind, focused_field: Option<CreateSwapField>) -> KeyContext {
    with_overlay(OverlayContext::CreateSwap(CreateSwapContext {
        mode,
        focused_field,
        path_value: "/swapfile".to_string(),
        completions_showing: false,
    }))
}

fn device_request() -> DeviceOpRequest {
    DeviceOpRequest {
        path: PathBuf::from("/swapfile"),
        kind: DeviceOpKind::Off,
        priority: Some(-2),
    }
}

/// Contexts where every key the scope reacts to is a listed one.
struct Probes {
    exhaustive: Vec<KeyContext>,
    /// Contexts with a text field: what the field takes as typed input is not a shortcut, so
    /// only the other keys are looked up.
    text_fields: Vec<KeyContext>,
}

impl Probes {
    fn only(exhaustive: Vec<KeyContext>) -> Self {
        Self {
            exhaustive,
            text_fields: vec![],
        }
    }
}

fn probes(scope: Scope) -> Probes {
    match scope {
        Scope::Global => Probes::only(
            [Tab::Overview, Tab::Processes, Tab::Devices, Tab::Tuning]
                .into_iter()
                .map(|tab| screen(tab, None, false))
                .collect(),
        ),
        Scope::Overview => Probes::only(vec![screen(Tab::Overview, None, false)]),
        Scope::Processes => Probes::only(vec![screen(Tab::Processes, None, false)]),
        Scope::Devices => {
            let mut contexts = Vec::new();
            for is_root in [false, true] {
                for (activity, is_file) in [
                    (SwapActivity::Active, true),
                    (SwapActivity::Active, false),
                    (SwapActivity::Inactive, true),
                ] {
                    contexts.push(screen(
                        Tab::Devices,
                        Some(SelectedDevice { activity, is_file }),
                        is_root,
                    ));
                }
            }
            Probes::only(contexts)
        }
        Scope::Tuning => Probes::only(vec![
            screen(Tab::Tuning, None, false),
            screen(Tab::Tuning, None, true),
        ]),
        Scope::TuningEdit => Probes::only(vec![with_overlay(OverlayContext::TuningEdit)]),
        Scope::Filter => Probes::only(vec![with_overlay(OverlayContext::Filter)]),
        Scope::ProcessDetail => Probes::only(vec![
            with_overlay(OverlayContext::ProcessDetail {
                pid: 1,
                confirm_kill: false,
            }),
            with_overlay(OverlayContext::ProcessDetail {
                pid: 1,
                confirm_kill: true,
            }),
        ]),
        Scope::DeviceConfirm => Probes::only(vec![with_overlay(OverlayContext::ConfirmDeviceOp(
            device_request(),
        ))]),
        Scope::DeviceDelete => Probes::only(vec![with_overlay(OverlayContext::ConfirmOffDelete(
            ConfirmOffDelete {
                path: PathBuf::from("/swapfile"),
                delete_file: true,
                active: true,
                fstab_line: Some("/swapfile none swap sw 0 0".to_string()),
                remove_fstab_line: false,
            },
        ))]),
        Scope::NewSwap => Probes {
            exhaustive: vec![
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::SizeUnit)),
                wizard(
                    CreateSwapModeKind::Form,
                    Some(CreateSwapField::ActivateAfter),
                ),
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::OnBoot)),
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::Submit)),
                wizard(CreateSwapModeKind::ConfirmActivateOnly, None),
                wizard(CreateSwapModeKind::Progress(CreationOutcome::Failed), None),
                wizard(
                    CreateSwapModeKind::Progress(CreationOutcome::Succeeded),
                    None,
                ),
            ],
            text_fields: vec![
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::Path)),
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::Size)),
                wizard(CreateSwapModeKind::Form, Some(CreateSwapField::Priority)),
            ],
        },
        Scope::Help => Probes::only(vec![with_overlay(OverlayContext::Help)]),
        Scope::Explain => Probes::only(vec![with_overlay(OverlayContext::Explain)]),
    }
}

/// The scope after `scope` in a fixed order. Exhaustive, so a new `Scope` variant does not
/// compile until it is placed here, and `every_scope_is_probed` then walks it.
fn successor(scope: Scope) -> Option<Scope> {
    match scope {
        Scope::Global => Some(Scope::Overview),
        Scope::Overview => Some(Scope::Processes),
        Scope::Processes => Some(Scope::Filter),
        Scope::Filter => Some(Scope::ProcessDetail),
        Scope::ProcessDetail => Some(Scope::Devices),
        Scope::Devices => Some(Scope::Tuning),
        Scope::Tuning => Some(Scope::TuningEdit),
        Scope::TuningEdit => Some(Scope::DeviceConfirm),
        Scope::DeviceConfirm => Some(Scope::DeviceDelete),
        Scope::DeviceDelete => Some(Scope::NewSwap),
        Scope::NewSwap => Some(Scope::Help),
        Scope::Help => Some(Scope::Explain),
        Scope::Explain => None,
    }
}

fn all_scopes() -> Vec<Scope> {
    let mut scopes = vec![Scope::Global];
    while let Some(next) = scopes.last().copied().and_then(successor) {
        scopes.push(next);
    }
    scopes
}

/// Scopes whose keys are read on a screen, next to the global ones.
fn is_screen_scope(scope: Scope) -> bool {
    matches!(
        scope,
        Scope::Overview | Scope::Processes | Scope::Devices | Scope::Tuning
    )
}

fn pressable_keys() -> Vec<KeyEvent> {
    let characters = (0x20u8..=0x7e).map(|byte| KeyCode::Char(char::from(byte)));
    let specials = [
        KeyCode::Enter,
        KeyCode::Esc,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
    ];
    let function_keys = (1..=12).map(KeyCode::F);
    characters
        .chain(specials)
        .chain(function_keys)
        .map(|code| KeyEvent::new(code, KeyModifiers::NONE))
        .chain([CTRL_C])
        .collect()
}

fn describe(key: KeyEvent) -> String {
    let name = match key.code {
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char(character) => character.to_string(),
        other => format!("{other:?}"),
    };
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        format!("Ctrl+{name}")
    } else {
        name
    }
}

fn is_documented(scope: Scope, key: KeyEvent) -> bool {
    let global = is_screen_scope(scope) || key == CTRL_C;
    bindings(scope).any(|binding| binding.covers(key))
        || (global && bindings(Scope::Global).any(|binding| binding.covers(key)))
}

/// The global keys are found as part of every screen scope, so this one is only checked the
/// other way round, by `every_help_entry_names_keys_that_do_something`.
#[test]
fn every_key_the_app_reacts_to_has_a_help_entry() {
    for scope in all_scopes() {
        if scope == Scope::Global {
            continue;
        }
        let Probes {
            exhaustive,
            text_fields,
        } = probes(scope);
        let contexts = exhaustive
            .iter()
            .map(|context| (context, true))
            .chain(text_fields.iter().map(|context| (context, false)));
        for (context, keys_are_actions) in contexts {
            for key in pressable_keys() {
                let Some(action) = resolve_key(key, context) else {
                    continue;
                };
                if !keys_are_actions && matches!(action, Action::CreateSwapInputEvent(_)) {
                    continue;
                }
                assert!(
                    is_documented(scope, key),
                    "{scope:?}: {} resolves to {action:?} but KEY_BINDINGS has no entry for it. \
                     Add a Binding::listed(Scope::{scope:?}, ...) line in src/help/mod.rs.",
                    describe(key)
                );
            }
        }
    }
}

#[test]
fn every_help_entry_names_keys_that_do_something() {
    for binding in KEY_BINDINGS {
        let Probes {
            exhaustive,
            text_fields,
        } = probes(binding.scope);
        let contexts: Vec<&KeyContext> = exhaustive.iter().chain(&text_fields).collect();
        let must_work_in_every_context = binding.scope == Scope::Global;
        match binding.keys {
            Keys::Listed(keys) => {
                for key in keys {
                    let accepted = |context: &&KeyContext| resolve_key(*key, context).is_some();
                    let works = if must_work_in_every_context && *key != CTRL_C {
                        contexts.iter().all(accepted)
                    } else {
                        contexts.iter().any(accepted)
                    };
                    assert!(
                        works,
                        "{:?}: the entry {:?} lists {} but resolve_key ignores it there",
                        binding.scope,
                        binding.label,
                        describe(*key)
                    );
                }
            }
            Keys::AnyPrintable => {
                let typed = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE);
                assert!(
                    contexts
                        .iter()
                        .any(|context| resolve_key(typed, context).is_some()),
                    "{:?}: the entry {:?} says any character, but a letter does nothing there",
                    binding.scope,
                    binding.label
                );
            }
        }
    }
}

#[test]
fn every_scope_has_entries() {
    for scope in all_scopes() {
        assert!(bindings(scope).next().is_some(), "{scope:?} has no entries");
    }
}

#[test]
fn help_and_explain_keys_are_typed_text_inside_a_text_field() {
    for character in ['?', 'i'] {
        let key = KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE);
        let in_filter = resolve_key(key, &with_overlay(OverlayContext::Filter));
        assert!(
            matches!(in_filter, Some(Action::FilterChar(typed)) if typed == character),
            "{character}: {in_filter:?}"
        );
        let in_path = resolve_key(
            key,
            &wizard(CreateSwapModeKind::Form, Some(CreateSwapField::Path)),
        );
        assert!(
            matches!(in_path, Some(Action::CreateSwapInputEvent(_))),
            "{character}: {in_path:?}"
        );
    }
}

#[test]
fn every_scope_is_probed() {
    let scopes = all_scopes();

    for scope in KEY_BINDINGS.iter().map(|binding| binding.scope) {
        assert!(
            scopes.contains(&scope),
            "{scope:?} has entries but is not probed"
        );
    }
    assert_eq!(scopes.len(), 13, "a new Scope must be added to `successor`");
}
