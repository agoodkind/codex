//! [ag] Exercise the production updater with a frozen writer and a private test home.

use super::*;
use std::env;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

fn signal_client(label: &str, pid: u32, expected: &str) -> Result<()> {
    let mut output = std::io::stdout().lock();
    writeln!(output, "{label} {pid}")?;
    output.flush()?;
    drop(output);
    let mut action = String::new();
    std::io::stdin().read_line(&mut action)?;
    ensure!(action.trim() == expected, "Expected {expected} on stdin");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires two isolated packages and a client that stops only the test writer"]
async fn ag_offline_live_update() -> Result<()> {
    let home = PathBuf::from(env::var("CODEX_TEST_OFFLINE_HOME")?).canonicalize()?;
    let codex = home.join("c");
    ensure!(
        home == PathBuf::from(env::var("HOME")?).canonicalize()?
            && codex == PathBuf::from(env::var("CODEX_HOME")?).canonicalize()?
            && codex == PathBuf::from(env::var("CODEX_SQLITE_HOME")?).canonicalize()?,
        "Use an isolated home with a private c directory"
    );
    let root = codex.join("packages/app-server-daemon");
    ensure!(root.canonicalize()? == root, "Use a private package root");
    let releases = root.join("releases");
    let original = format!("0.179.0-{TARGET}");
    let previous = releases.join(&original);
    let name = format!("0.180.0-{TARGET}");
    let next = releases.join(&name);
    for binary in [previous.join("bin/codex"), next.join("bin/codex")] {
        ensure!(
            binary.canonicalize()? == binary,
            "Use local copies of the CLI"
        );
    }
    let daemon = Daemon::from_environment()?;
    let settings = daemon.load_settings().await?;
    let stage = tempfile::tempdir_in(&root)?;
    let successor = Daemon {
        pid_file: daemon.pid_file.with_file_name("daemon-successor.pid"),
        ..daemon.clone()
    };
    ensure!(
        !settings.auto_update_enabled
            && !daemon.pid_file.try_exists()?
            && !successor.pid_file.try_exists()?
            && !pending(&daemon)?,
        "Use a fresh test home with automatic updates disabled"
    );
    symlink(&previous, root.join("current"))?;
    fs::write(root.join("auto-update-version"), &original)?;
    fs::rename(&next, stage.path().join("payload"))?;
    let server = pid_backend(daemon.backend_paths(&settings));
    let worker = pid_backend(successor.backend_paths(&settings));
    let pid = server
        .start()
        .await?
        .context("Expected a new test server")?;
    let result = async {
        daemon.wait_until_ready().await?;
        signal_client("OFFLINE_READY", pid, "update")?;
        let mut cancel = std::pin::pin!(std::future::pending());
        let (_, outcome) = super::super::apply_download(
            &daemon,
            &root,
            &previous,
            stage.path(),
            &name,
            cancel.as_mut(),
            Source::Manual,
        )
        .await?;
        let target = server.active_pid().await?;
        ensure!(
            target != pid && matches!(outcome, Some(RestartIfRunningOutcome::Restarted)),
            "The replacement did not start"
        );
        signal_client("OFFLINE_PROMOTED", target, "stop")
    }
    .await;
    let old = server.stop_with_grace(0).await;
    worker.stop_with_grace(0).await?;
    old?;
    result
}
