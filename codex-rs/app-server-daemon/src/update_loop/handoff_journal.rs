//! [ag] Record the identities needed to resume coordination after updater exit.
//! The journal never stores conversation content, credentials, or tool requests.

use super::Handoff;
use super::Phase;
use super::Source;
use crate::Daemon;
use crate::client::UpdateRequest;
use crate::managed_install::ExecutableIdentity;
use crate::settings::DaemonSettings;
use anyhow::Context;
use anyhow::Result;
use codex_daemon_updates::handoff::diagnostics::Failures;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

#[derive(Serialize, Deserialize)]
pub(super) struct Journal {
    pub(super) original: String,
    pub(super) release: String,
    pub(super) identity: ExecutableIdentity,
    pub(super) target: ExecutableIdentity,
    pub(super) settings: DaemonSettings,
    pub(super) source: Source,
    pub(super) source_pid: u32,
    pub(super) successor_pid: u32,
    pub(super) phase: Phase,
    pub(super) recoverable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) offline_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) writer_ids: Vec<String>,
    started_ms: u64,
    #[serde(default)]
    pub(super) cutover_started_ms: Option<u64>,
    #[serde(default)]
    pub(super) forced: bool,
    #[serde(default)]
    pub(super) transferred: Option<usize>,
    #[serde(default)]
    pub(super) interrupted: Option<usize>,
    #[serde(default)]
    pub(super) source_exited_ms: Option<u64>,
    #[serde(flatten)]
    failures: Failures,
}

#[derive(Serialize)]
struct SavedJournalV1<'a> {
    schema_version: u64,
    #[serde(flatten)]
    journal: &'a Journal,
}

fn decode_journal(bytes: &[u8]) -> Result<Journal> {
    let mut saved: Value = serde_json::from_slice(bytes)?;
    let fields = saved
        .as_object_mut()
        .context("Expected a daemon handoff record")?;
    if let Some(version) = fields.remove("schema_version") {
        anyhow::ensure!(
            version.as_u64() == Some(1),
            "Unsupported daemon handoff record version"
        );
    }
    for field in ["first_failure", "last_failure"] {
        if fields
            .get(field)
            .is_some_and(|value| !value.is_null() && !value.is_string())
        {
            fields.remove(field);
            tracing::warn!(
                field,
                "Codex could not restore a daemon handoff diagnostic."
            );
        }
    }
    for field in ["transferred", "interrupted"] {
        if fields.get(field).is_some_and(|value| {
            !value.is_null()
                && value
                    .as_u64()
                    .is_none_or(|number| usize::try_from(number).is_err())
        }) {
            fields.remove(field);
            tracing::warn!(
                field,
                "Codex could not restore a daemon handoff diagnostic."
            );
        }
    }
    if fields
        .get("cutover_started_ms")
        .is_some_and(|value| !value.is_null() && !value.is_u64())
    {
        fields.remove("cutover_started_ms");
        tracing::warn!("Codex could not restore the daemon cutover start time.");
    }
    if fields
        .get("forced")
        .is_some_and(|value| !value.is_boolean())
    {
        fields.remove("forced");
        tracing::warn!("Codex could not restore whether the daemon used a forced cutover.");
    }
    if fields
        .get("repeated_failures")
        .is_some_and(|value| !value.is_u64())
    {
        fields.remove("repeated_failures");
        tracing::warn!("Codex could not restore the repeated daemon handoff failure count.");
    }
    Ok(serde_json::from_value(saved)?)
}

pub(super) fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn path(daemon: &Daemon) -> PathBuf {
    daemon.pid_file.with_extension("handoff.json")
}

pub(crate) fn pending(daemon: &Daemon) -> Result<bool> {
    Ok(path(daemon).try_exists()?)
}

pub(crate) async fn diagnostics(daemon: &Daemon) -> Result<Option<Value>> {
    let Some(journal) = Journal::read(daemon)? else {
        return Ok(None);
    };
    let mut output = journal.summary();
    if journal.recoverable {
        match UpdateRequest::transfer_query(&daemon.socket_path, "diagnostics").await {
            Ok(reply) => output["ownership"] = serde_json::from_str(&reply)?,
            Err(_) => output["ownership"] = json!({"phase": "unavailable"}),
        }
    }
    Ok(Some(output))
}

fn journal_path(home: &Path) -> PathBuf {
    home.join(crate::STATE_DIR_NAME)
        .join(crate::DAEMON_PID_FILE_NAME)
        .with_extension("handoff.json")
}

/// Source identity, exit time in milliseconds, possible thread IDs and the update ID.
pub type RecoverySource = (String, u64, Vec<String>, String);

/// Only the successor may inspect its predecessor's chats after the writer exits.
pub fn recovery_source(home: &Path) -> Result<Option<RecoverySource>> {
    let Some(record) = Journal::read_path(&journal_path(home))? else {
        return Ok(None);
    };
    if !record.phase.is_recovery_reader(
        record.recoverable,
        record.source_pid,
        record.successor_pid,
        std::process::id(),
    ) {
        return Ok(None);
    }
    let Some((key, exited)) =
        codex_daemon_cutover::exited_writer(record.writer_key(), record.source_exited_ms)
    else {
        return Ok(None);
    };
    let update = format!("{}-{}", record.source_pid, record.successor_pid);
    Ok(Some((key.to_owned(), exited, record.writer_ids, update)))
}

// [ag] Read the same journal as daemon version without probing a socket from the terminal.
pub(crate) fn replacement(home: &Path, selected: &str) -> Result<Option<String>> {
    let Some(journal) = Journal::read_path(&journal_path(home))? else {
        return Ok(None);
    };
    codex_daemon_updates::handoff::install::visible_replacement(
        journal.phase.shows_replacement(journal.successor_pid),
        selected,
        &journal.original,
        &journal.release,
        super::TARGET,
    )
    .map(|version| version.map(str::to_owned))
}

impl Journal {
    fn writer_key(&self) -> Option<&str> {
        self.offline_key
            .as_deref()
            .filter(|key| blake3::Hash::from_hex(key.as_bytes()).is_ok())
    }

    pub(super) fn new(plan: &Handoff<'_>, source_pid: u32) -> Result<Self> {
        Ok(Self {
            original: plan
                .previous
                .file_name()
                .and_then(|name| name.to_str())
                .context("Invalid original release name")?
                .to_owned(),
            release: plan.name.to_owned(),
            identity: plan.identity.clone(),
            target: plan.target.clone(),
            settings: plan.settings.clone(),
            source: plan.source,
            source_pid,
            successor_pid: 0,
            phase: Phase::Starting,
            recoverable: false,
            offline_key: None,
            writer_ids: Vec::new(),
            started_ms: timestamp(),
            cutover_started_ms: None,
            source_exited_ms: None,
            forced: false,
            transferred: None,
            interrupted: None,
            failures: Failures::default(),
        })
    }

    pub(super) fn read(daemon: &Daemon) -> Result<Option<Self>> {
        Self::read_path(&path(daemon))
    }

    fn read_path(path: &std::path::Path) -> Result<Option<Self>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(
                decode_journal(&bytes).context("Invalid daemon handoff journal")?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn summary(&self) -> Value {
        json!({
            "updateId": format!("{}-{}", self.source_pid, self.successor_pid),
            "sourcePid": self.source_pid,
            "successorPid": self.successor_pid,
            "previous": self.original,
            "target": self.release,
            "trigger": self.source.label(),
            "phase": self.phase,
            "elapsedMs": timestamp().saturating_sub(self.started_ms),
            "cutoverStartedMs": self.cutover_started_ms,
            "sourceExitedMs": self.source_exited_ms,
            "forced": self.forced,
            "transferred": self.transferred,
            "interrupted": self.interrupted,
            "firstFailure": self.failures.first(),
            "lastFailure": self.failures.last(),
            "repeatedFailures": self.failures.repeated(),
        })
    }

    pub(super) fn record(&self, action: &'static str) {
        let mut fields = self.summary();
        fields["action"] = json!(action);
        crate::diagnostics::event("daemon_handoff", fields);
    }

    pub(super) fn persist(&self, daemon: &Daemon) -> Result<()> {
        Self::write(
            path(daemon),
            &SavedJournalV1 {
                schema_version: 1,
                journal: self,
            },
        )
    }

    fn write(file: PathBuf, value: &impl Serialize) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(
            file.parent().context("Missing daemon state directory")?,
        )?;
        serde_json::to_writer(&mut temp, value)?;
        temp.as_file().sync_all()?;
        temp.persist(file)?;
        Ok(())
    }

    pub(super) fn advance(&mut self, daemon: &Daemon, phase: Phase) -> Result<()> {
        self.phase = phase;
        self.persist(daemon)?;
        self.record("advanced");
        Ok(())
    }

    pub(super) fn failure(
        &mut self,
        daemon: &Daemon,
        operation: &str,
        error: &anyhow::Error,
    ) -> Result<()> {
        if !self.failures.record(operation, error) {
            return Ok(());
        }
        self.record("failed");
        self.persist(daemon)
    }

    pub(super) fn finish(&self, daemon: &Daemon, action: &'static str) -> Result<()> {
        self.record(action);
        // [ag] The foreground CLI can exit before a tracing subscriber flushes.
        // Retain the last result separately from the active recovery reservation.
        let mut outcome = self.summary();
        outcome["outcome"] = json!(action);
        if let Err(error) = Self::write(
            daemon.pid_file.with_extension("handoff.last.json"),
            &outcome,
        ) {
            tracing::warn!(%error, "Cannot save the daemon handoff outcome");
        }
        fs::remove_file(path(daemon))?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "handoff_journal/recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    pub(super) fn test_daemon(home: &std::path::Path) -> Daemon {
        Daemon {
            caller: crate::Caller::LifecycleCommand,
            socket_path: home.join("server.sock"),
            pid_file: home.join("daemon.pid"),
            update_pid_file: home.join("daemon-updater.pid"),
            operation_lock_file: home.join("daemon.lock"),
            settings_file: home.join("settings.json"),
            managed_codex_bin: home.join("missing-bin"),
        }
    }

    pub(super) fn test_journal(home: &Path, daemon: &Daemon) -> Result<Journal> {
        let exe = ExecutableIdentity {
            digest: [1; 32],
            path_digest: None,
        };
        let previous = format!("0.177.4+ag.15-{}", crate::FORK_TARGET);
        let plan = Handoff {
            daemon,
            root: home,
            previous: std::path::Path::new(&previous),
            stage: home,
            name: &format!("0.177.4+ag.16-{}", crate::FORK_TARGET),
            identity: exe.clone(),
            target: exe,
            settings: DaemonSettings::default(),
            source: Source::Manual,
        };
        Journal::new(&plan, 10)
    }

    #[test]
    fn ag_offline_recovery_checks_writer_phase_and_owner() -> Result<()> {
        let home = tempfile::tempdir()?;
        let state = home.path().join(crate::STATE_DIR_NAME);
        fs::create_dir(&state)?;
        let daemon = test_daemon(&state);
        let this = std::process::id();
        let other = this + 1;
        let mut record = test_journal(home.path(), &daemon)?;
        record.source_pid = this;
        record.successor_pid = other;
        record.recoverable = true;
        let key = "a".repeat(64);
        record.offline_key = Some(key.clone());
        record.advance(&daemon, Phase::Routing)?;
        assert_eq!(recovery_source(home.path())?, None);
        record.source_pid = other;
        record.successor_pid = this;
        record.advance(&daemon, Phase::Restarting)?;
        assert_eq!(recovery_source(home.path())?, None);
        record.source_exited_ms = Some(42);
        record.writer_ids = vec!["chat".into()];
        record.persist(&daemon)?;
        assert_eq!(
            recovery_source(home.path())?,
            Some((
                key,
                42,
                record.writer_ids.clone(),
                format!("{other}-{this}")
            ))
        );
        record.successor_pid = this + 2;
        record.persist(&daemon)?;
        assert_eq!(recovery_source(home.path())?, None);
        record.successor_pid = this;
        record.advance(&daemon, Phase::Promoted)?;
        assert_eq!(recovery_source(home.path())?, None);
        Ok(())
    }

    #[tokio::test]
    async fn ag_handoff_diagnostics_preserve_first_failure_and_recovery() -> Result<()> {
        let home = tempfile::tempdir()?;
        let state = home.path().join(crate::STATE_DIR_NAME);
        fs::create_dir(&state)?;
        let daemon = test_daemon(&state);
        assert_eq!(diagnostics(&daemon).await?, None);
        let mut journal = test_journal(home.path(), &daemon)?;
        journal.successor_pid = 20;
        journal.advance(&daemon, Phase::Routing)?;
        assert_eq!(
            replacement(home.path(), "0.177.4+ag.15")?.as_deref(),
            Some("0.177.4+ag.16")
        );
        assert_eq!(replacement(home.path(), "0.177.4+ag.16")?, None);
        let error = anyhow::anyhow!("sensitive child output");
        journal.failure(&daemon, "transfer_chats", &error)?;
        for _ in 0..3 {
            journal.failure(&daemon, "transfer_chats", &error)?;
        }
        journal.advance(&daemon, Phase::Reverting)?;
        assert_eq!(replacement(home.path(), "0.177.4+ag.15")?, None);
        let mut restarted = Journal::read(&daemon)?.unwrap();
        restarted.failure(&daemon, "rollback", &error)?;
        let status = daemon.version().await?.handoff.unwrap();
        assert_eq!(status["updateId"], "10-20");
        assert_eq!(status["firstFailure"], "transfer_chats");
        assert_eq!(status["lastFailure"], "rollback");
        assert_eq!(status["repeatedFailures"], 3);
        assert_eq!(status["phase"], "reverting");
        assert!(!fs::read_to_string(path(&daemon))?.contains("sensitive"));
        restarted.finish(&daemon, "restored")?;
        assert!(!pending(&daemon)?);
        let saved: Value = serde_json::from_slice(&fs::read(
            daemon.pid_file.with_extension("handoff.last.json"),
        )?)?;
        assert_eq!(saved["firstFailure"], "transfer_chats");
        assert_eq!(saved["repeatedFailures"], 3);
        assert_eq!(saved["outcome"], "restored");
        assert!(daemon.version().await.is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ag_restart_rejects_corrupt_handoff_instead_of_starting_an_update() -> Result<()> {
        let home = tempfile::tempdir()?;
        let daemon = test_daemon(home.path());
        fs::write(path(&daemon), b"{")?;
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        let failure = super::super::recover(&daemon, home.path(), terminate.recv())
            .await
            .unwrap_err();
        assert_eq!(failure.to_string(), "Invalid daemon handoff journal");
        assert!(pending(&daemon)?);
        Ok(())
    }
}
