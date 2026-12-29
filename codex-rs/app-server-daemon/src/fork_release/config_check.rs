//! [ag] Check that a release can load the current configuration before selecting it.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::io::Seek;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

const RECORD: &str = "rejected-configuration.json";
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(20);
// Managed settings can change without changing the user's file.
const RECHECK: Duration = Duration::from_secs(60 * 60);
const MAX_REASON: usize = 600;

/// The release started but refused the configuration. The package itself is valid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigRejected {
    version: String,
    reason: String,
}

impl std::fmt::Display for ConfigRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Codex {} cannot load your configuration. {}",
            self.version, self.reason
        )
    }
}

impl std::error::Error for ConfigRejected {}

#[derive(Serialize, Deserialize)]
struct Record {
    rejected: ConfigRejected,
    config: Option<(u64, SystemTime)>,
    checked: SystemTime,
}

fn stamp(home: &Path) -> Option<(u64, SystemTime)> {
    let metadata = fs::metadata(home.join("config.toml")).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

/// Skip another download until the configuration changes or an hour passes.
pub fn recorded_rejection(
    root: &Path,
    home: &Path,
    version: &str,
    now: SystemTime,
) -> Result<Option<ConfigRejected>> {
    let bytes = match fs::read(root.join(RECORD)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let record: Record =
        serde_json::from_slice(&bytes).context("Invalid configuration check record")?;
    let recent = now
        .duration_since(record.checked)
        .is_ok_and(|age| age < RECHECK);
    let same = record.rejected.version == version && record.config == stamp(home);
    Ok((recent && same).then_some(record.rejected))
}

pub fn record_rejection(
    root: &Path,
    home: &Path,
    rejected: &ConfigRejected,
    now: SystemTime,
) -> Result<()> {
    let file = tempfile::NamedTempFile::new_in(root)?;
    let record = Record {
        rejected: rejected.clone(),
        config: stamp(home),
        checked: now,
    };
    serde_json::to_writer(file.as_file(), &record)?;
    file.persist(root.join(RECORD))?;
    Ok(())
}

/// Load the configuration with another executable. This command does not contact the daemon.
pub fn check_config(cli: &Path, version: &str, home: &Path, cwd: &Path) -> Result<()> {
    let mut errors = tempfile::tempfile()?;
    let mut child = Command::new(cli)
        .args(["features", "list"])
        .env("CODEX_HOME", home)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors.try_clone()?)
        .spawn()
        .with_context(|| format!("Cannot start Codex {version}"))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= LOAD_TIMEOUT {
            child.kill()?;
            child.wait()?;
            anyhow::bail!("Codex {version} did not finish loading your configuration");
        }
        std::thread::sleep(POLL);
    };
    if status.success() {
        return Ok(());
    }
    ensure!(
        status.code().is_some(),
        "Codex {version} crashed while loading your configuration ({status})"
    );
    let mut output = String::new();
    errors.rewind()?;
    errors.read_to_string(&mut output)?;
    Err(ConfigRejected {
        version: version.to_owned(),
        reason: reason(&output),
    }
    .into())
}

// TOML parse errors quote the source line, which can contain a credential.
fn reason(output: &str) -> String {
    let error = output
        .rfind("Error: ")
        .map_or(output, |start| &output[start + "Error: ".len()..]);
    let text = error
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && *line != "Caused by:"
                && *line != "failed to load bootstrap configuration"
                && !line
                    .trim_start_matches(|digit: char| digit.is_ascii_digit())
                    .trim_start()
                    .starts_with('|')
        })
        .collect::<Vec<_>>()
        .join(" ");
    text.chars().take(MAX_REASON).collect()
}

#[cfg(all(test, unix))]
#[path = "config_check_tests.rs"]
mod tests;
