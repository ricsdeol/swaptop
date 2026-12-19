use crossterm::{
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::io::Result;
use std::io::Stdout;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Tui = Terminal<CrosstermBackend<Stdout>>;

/// Tracks whether the terminal is in raw mode on the alternate screen, so the several
/// restore paths (panic hook, explicit restore, guard drop) undo it exactly once.
struct TerminalState {
    active: AtomicBool,
}

impl TerminalState {
    const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
        }
    }

    fn mark_active(&self) {
        self.active.store(true, Ordering::SeqCst);
    }

    fn restore_once(&self, restore: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        if self.active.swap(false, Ordering::SeqCst) {
            restore()
        } else {
            Ok(())
        }
    }
}

static TERMINAL: TerminalState = TerminalState::new();

/// Restores the terminal when dropped, so an early return or unwind never leaves it in raw mode.
pub struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = restore_raw();
    }
}

pub fn init() -> Result<(Tui, TerminalGuard)> {
    // Ensure terminal is always restored even if a panic occurs mid-render.
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_details| {
        let _ = restore_raw();
        original_hook(panic_details);
    }));

    enable_raw_mode()?;
    TERMINAL.mark_active();
    let guard = TerminalGuard;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    let terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    Ok((terminal, guard))
}

pub fn restore() -> Result<()> {
    restore_raw()
}

fn restore_raw() -> std::io::Result<()> {
    TERMINAL.restore_once(|| {
        disable_raw_mode()?;
        execute!(std::io::stdout(), LeaveAlternateScreen)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn restore_runs_once_however_many_paths_ask() {
        let state = TerminalState::new();
        state.mark_active();
        let restores = Cell::new(0);
        let restore = || {
            restores.set(restores.get() + 1);
            Ok(())
        };

        state.restore_once(restore).unwrap();
        state.restore_once(restore).unwrap();
        state.restore_once(restore).unwrap();

        assert_eq!(restores.get(), 1);
    }

    #[test]
    fn restore_is_skipped_when_the_terminal_was_never_entered() {
        let state = TerminalState::new();
        let restores = Cell::new(0);

        state
            .restore_once(|| {
                restores.set(restores.get() + 1);
                Ok(())
            })
            .unwrap();

        assert_eq!(restores.get(), 0);
    }

    #[test]
    fn restore_runs_again_after_the_terminal_is_re_entered() {
        let state = TerminalState::new();
        let restores = Cell::new(0);
        let restore = || {
            restores.set(restores.get() + 1);
            Ok(())
        };

        state.mark_active();
        state.restore_once(restore).unwrap();
        state.mark_active();
        state.restore_once(restore).unwrap();

        assert_eq!(restores.get(), 2);
    }

    #[test]
    fn failed_restore_is_reported_and_not_retried() {
        let state = TerminalState::new();
        state.mark_active();

        let result = state.restore_once(|| Err(std::io::Error::other("tty gone")));

        assert!(result.is_err());
        assert!(state.restore_once(|| panic!("must not retry")).is_ok());
    }
}
