//! [ag] Launch a saved side chat from the foreground CLI and confirm writable startup.

use codex_protocol::ThreadId;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::time::timeout;

mod launcher;
#[cfg(test)]
mod tests;

pub(crate) enum LaunchError {
    Rejected(String),
    Unconfirmed(String),
}

pub(crate) struct Request {
    launch: launcher::Launch,
    signal: Signal,
}

// The source creates a fresh session ID for each request. Only a CLI with the
// matching Codex home and an editable view of that session can confirm it.
struct Signal(PathBuf);

fn directory(home: &Path, id: ThreadId) -> PathBuf {
    home.join(format!(".continue-{id}"))
}

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("ready"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub(crate) fn acknowledge(home: &Path, id: ThreadId) {
    let dir = directory(home, id);
    if dir.is_dir()
        && let Err(error) = std::fs::File::create_new(dir.join("ready"))
    {
        tracing::warn!(%error, "Could not confirm the saved session");
    }
}

impl Request {
    pub(crate) fn prepare(
        home: &Path,
        cwd: &Path,
        id: ThreadId,
        embedded: bool,
    ) -> Result<Option<Self>, String> {
        // A test binary cannot resume a session.
        if cfg!(test) {
            return Ok(None);
        }
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        let Some(launch) = launcher::plan(
            codex_terminal_detection::terminal_info(),
            |key| std::env::var(key).ok(),
            cwd,
            &exe,
            &id.to_string(),
            embedded,
        )?
        else {
            return Ok(None);
        };
        let path = directory(home, id);
        std::fs::create_dir(&path)
            .map_err(|err| format!("Cannot prepare session confirmation: {err}"))?;
        Ok(Some(Self {
            launch,
            signal: Signal(path),
        }))
    }

    pub(crate) async fn launch(&mut self) -> Result<(), LaunchError> {
        let label = self.launch.label;
        let child = self
            .launch
            .command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| LaunchError::Rejected(format!("Cannot launch {label}: {error}")))?;
        let output = timeout(Duration::from_secs(10), child.wait_with_output())
            .await
            .map_err(|_| LaunchError::Unconfirmed(format!("{label} did not confirm the launch.")))?
            .map_err(|error| {
                LaunchError::Unconfirmed(format!("Lost contact with {label}: {error}"))
            })?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            let reason = error
                .lines()
                .next()
                .unwrap_or("Check the terminal settings.");
            return Err(LaunchError::Rejected(format!(
                "{label} rejected the launch. {reason}"
            )));
        }
        Ok(())
    }

    pub(crate) async fn confirm(self) -> Result<(), String> {
        let ready = self.signal.0.join("ready");
        let wait = async {
            while !tokio::fs::try_exists(&ready)
                .await
                .map_err(|err| err.to_string())?
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok(())
        };
        timeout(Duration::from_secs(30), wait).await.map_err(|_| {
            format!(
                "Codex could not confirm that {} opened the saved session.",
                self.launch.label
            )
        })?
    }
}
