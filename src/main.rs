#![cfg_attr(
    test,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "tests fail by panicking, so unwrap and expect are the assertion"
    )
)]

use std::io::IsTerminal;
use std::time::{Duration, Instant, SystemTime};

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
mod report;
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

fn exit_with_usage_error(message: &str) -> ! {
    eprintln!("swaptop: {message}\nTry 'swaptop --help' for more information.");
    std::process::exit(2);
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
            print_to_stdout(&cli::help())?;
            return Ok(());
        }
        cli::CliRequest::Report(options) => return run_report(options).await,
        cli::CliRequest::UnknownArgument(argument) => {
            exit_with_usage_error(&format!("unknown argument '{argument}'"));
        }
        cli::CliRequest::InvalidArgument(message) => exit_with_usage_error(&message),
    }

    if !std::io::stdout().is_terminal() {
        eprintln!(
            "swaptop: the interactive UI needs a terminal.\n\
             Agents and scripts: run 'swaptop report' for JSON output (see 'swaptop --help')."
        );
        std::process::exit(2);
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
                    state.set_tuning_setup_visible(ui::tuning_setup_visible(screen, &state));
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

/// `swaptop report`: the same bridge and reducer as the TUI, printing JSON Lines instead of
/// drawing. No startup snapshot: the first tick collects at once and the warm-up covers the rest.
async fn run_report(options: report::ReportOptions) -> Result<()> {
    color_eyre::install()?;
    let backend = platform::factory::detect()?;
    let kernel_release = backend.kernel_release();
    let state = AppState::new(backend.capabilities(), platform::running_as_root());

    let shutdown = CancellationToken::new();
    shutdown::cancel_on_termination_signals(shutdown.clone())?;

    let (action_tx, action_rx) = mpsc::unbounded_channel::<Action>();
    let bridge = PlatformBridge::spawn_with_backend(backend, action_tx);
    let session = report::ReportSession::new(
        state,
        options,
        kernel_release,
        Instant::now(),
        SystemTime::now(),
    );
    let result = report_loop(session, &bridge, shutdown, action_rx).await;
    bridge.shutdown();
    result
}

async fn report_loop(
    mut session: report::ReportSession,
    bridge: &PlatformBridge,
    shutdown: CancellationToken,
    mut action_rx: mpsc::UnboundedReceiver<Action>,
) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    if let Some(command) = session.start() {
        bridge.send(command)?;
    }
    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        let step = tokio::select! {
            _ = shutdown.cancelled() => break,

            action = action_rx.recv() => {
                session.handle(action.ok_or(BridgeClosed)?, Instant::now())
            }

            _ = tick.tick() => {
                bridge.ensure_running()?;
                report::Step { command: session.tick(), ..report::Step::default() }
            }
        };
        if let Some(command) = step.command {
            bridge.send(command)?;
        }
        if report::write_lines(&mut stdout, &step.lines)? == report::Output::Closed {
            return Ok(());
        }
        if step.finished {
            break;
        }
    }
    report::write_lines(&mut stdout, &session.finish(Instant::now()))?;
    Ok(())
}
