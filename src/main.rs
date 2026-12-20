#![cfg_attr(
    test,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "tests fail by panicking, so unwrap and expect are the assertion"
    )
)]

use std::time::{Duration, Instant};

use color_eyre::Result;
use crossterm::event::{Event as CrosstermEvent, EventStream};
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};
use tokio_util::sync::CancellationToken;

mod actions;
mod app;
mod cli;
mod commands;
mod create_swap;
mod format;
mod help;
mod input;
mod platform;
mod platform_bridge;
mod shutdown;
#[cfg(test)]
mod test_support;
mod tui;
mod ui;

use actions::Action;
use app::AppState;
use platform::MemSnapshot;
use platform_bridge::{BridgeClosed, PlatformBridge};

/// Writes a CLI answer, treating a closed stdout (`swaptop --help | head -0`) as success.
fn print_to_stdout(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    match writeln!(std::io::stdout(), "{text}") {
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    match cli::parse_args(std::env::args().skip(1)) {
        cli::CliRequest::RunTui => {}
        cli::CliRequest::PrintVersion => {
            print_to_stdout(cli::VERSION_LINE)?;
            return Ok(());
        }
        cli::CliRequest::PrintHelp => {
            print_to_stdout(cli::HELP)?;
            return Ok(());
        }
        cli::CliRequest::UnknownArgument(argument) => {
            eprintln!(
                "swaptop: unknown argument '{argument}'\nTry 'swaptop --help' for more information."
            );
            std::process::exit(2);
        }
    }

    color_eyre::install()?;

    let mut backend = platform::factory::detect()?;
    let mut state = AppState::new(backend.capabilities(), platform::running_as_root());
    let snapshot = MemSnapshot {
        timestamp: Instant::now(),
        ram: backend.system_ram()?,
        swap: backend.system_swap()?,
        kernel: backend.kernel_memory_stats(),
        devices: backend.swap_devices()?,
        processes: vec![],
        zswap: backend.zswap_status(),
    };
    state.handle_action(Action::UpdateSnapshot(snapshot));

    let shutdown = CancellationToken::new();
    shutdown::cancel_on_termination_signals(shutdown.clone())?;

    let (mut terminal, terminal_guard) = tui::init()?;

    let (action_tx, action_rx) = mpsc::unbounded_channel::<Action>();
    let bridge = PlatformBridge::spawn_with_backend(backend, action_tx);

    let result = run(&mut terminal, state, &bridge, shutdown, action_rx).await;
    let restored = tui::restore();
    drop(terminal_guard);
    // Joins any create-swap job (bounded), so its partial file is gone before the process exits.
    bridge.shutdown();
    result?;
    Ok(restored?)
}

async fn run(
    terminal: &mut tui::Tui,
    mut state: AppState,
    bridge: &PlatformBridge,
    shutdown: CancellationToken,
    mut action_rx: mpsc::UnboundedReceiver<Action>,
) -> Result<()> {
    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frame_tick = interval(Duration::from_millis(33));
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut events = EventStream::new();

    while !state.should_quit {
        let action = tokio::select! {
            _ = shutdown.cancelled() => break,

            action = action_rx.recv() => action.ok_or(BridgeClosed)?,

            _ = tick.tick() => {
                bridge.ensure_running()?;
                Action::Tick
            }

            _ = frame_tick.tick() => {
                if let Some(command) = state.due_command(Instant::now()) {
                    bridge.send(command)?;
                }
                if state.take_redraw() {
                    let screen = ratatui::layout::Rect::from(terminal.size()?);
                    state.set_overview_metrics_visible(ui::overview_metrics_visible(screen, &state));
                    terminal.draw(|frame| ui::render(frame, &state))?;
                }
                continue;
            }

            event = events.next() => match event {
                Some(Ok(CrosstermEvent::Key(key))) => {
                    state.request_redraw();
                    let key_context = input::KeyContext::from_state(&state);
                    match input::resolve_key(key, &key_context) {
                        Some(action) => action,
                        None => continue,
                    }
                }
                Some(Ok(CrosstermEvent::Resize(..))) => {
                    state.request_redraw();
                    continue;
                }
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(error.into()),
                None => break,
            },
        };
        if let Some(command) = state.handle_action(action) {
            bridge.send(command)?;
        }
    }

    Ok(())
}
