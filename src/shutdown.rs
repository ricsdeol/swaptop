use std::io;

use tokio_util::sync::CancellationToken;

/// Cancels `token` on SIGINT, SIGTERM or SIGHUP. In raw mode Ctrl+C reaches the app as a key,
/// so these cover `kill` and a closing terminal, which would otherwise leave the tty in raw mode.
/// The handlers are installed before returning, so a signal that arrives right after is not lost.
#[cfg(unix)]
pub fn cancel_on_termination_signals(token: CancellationToken) -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    tokio::spawn(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
        token.cancel();
    });
    Ok(())
}

#[cfg(not(unix))]
pub fn cancel_on_termination_signals(token: CancellationToken) -> io::Result<()> {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            token.cancel();
        }
    });
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use nix::sys::signal::{Signal, raise};
    use rstest::rstest;
    use std::time::Duration;

    #[rstest]
    #[case::interrupt(Signal::SIGINT)]
    #[case::terminate(Signal::SIGTERM)]
    #[case::hangup(Signal::SIGHUP)]
    #[tokio::test]
    async fn termination_signal_cancels_the_shutdown_token(#[case] signal: Signal) {
        let token = CancellationToken::new();
        cancel_on_termination_signals(token.clone()).unwrap();

        raise(signal).unwrap();

        tokio::time::timeout(Duration::from_secs(5), token.cancelled())
            .await
            .expect("token was not cancelled after the signal");
    }

    #[tokio::test]
    async fn token_stays_alive_until_a_signal_arrives() {
        let token = CancellationToken::new();
        cancel_on_termination_signals(token.clone()).unwrap();

        assert!(!token.is_cancelled());
    }
}
