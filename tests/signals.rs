#![cfg(test)]

use std::process::Command;
use std::time::Duration;

use ratatoist::terminal;

// One test for all signals: every shutdown future in the process sees every
// signal, so separate tests running in parallel would pass on each other's.
// Several threads, as in the binary, so a signal is taken in while the
// editor blocks this one.
#[tokio::test(flavor = "multi_thread")]
async fn signals_ask_ratatoist_to_shut_down_except_an_interrupt_during_the_editor() {
    for signal in ["INT", "TERM", "HUP"] {
        let shutdown = terminal::shutdown_signal().unwrap();

        kill(signal);

        assert!(
            tokio::time::timeout(Duration::from_secs(2), shutdown)
                .await
                .is_ok(),
            "SIG{signal} did not resolve the shutdown future"
        );
    }

    // Ctrl-C in a non-terminal editor (`code --wait`) reaches ratatoist's
    // process group too; the editor here sends it while it runs.
    let pid = std::process::id();
    // SAFETY: this binary has this one test, and nothing else reads the
    // environment while it is set.
    unsafe { std::env::set_var("EDITOR", format!("kill -INT {pid}; sleep 0.2; true")) };
    let dir = std::env::temp_dir().join(format!("ratatoist-signals-{pid}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.toml");
    std::fs::write(&file, "").unwrap();

    let mut shutdown = std::pin::pin!(terminal::shutdown_signal().unwrap());
    terminal::edit_file(&file).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(500), &mut shutdown)
            .await
            .is_err(),
        "SIGINT during the editor resolved the shutdown future"
    );

    kill("INT");
    assert!(
        tokio::time::timeout(Duration::from_secs(2), &mut shutdown)
            .await
            .is_ok(),
        "SIGINT after the editor did not resolve the shutdown future"
    );

    unsafe { std::env::set_var("EDITOR", format!("kill -TERM {pid}; sleep 0.2; true")) };
    let shutdown = terminal::shutdown_signal().unwrap();
    terminal::edit_file(&file).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), shutdown)
            .await
            .is_ok(),
        "SIGTERM during the editor did not resolve the shutdown future"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// As `kill -<signal> <pid>` from a shell would.
fn kill(signal: &str) {
    let sent = Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(std::process::id().to_string())
        .status()
        .unwrap();
    assert!(sent.success(), "kill -{signal} failed");
}
