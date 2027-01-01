//! [ag] Check shell snapshots against the turn's launch revision and sandbox.

use super::TurnEnvironment;
use crate::shell_snapshot::CAPTURE_ENV;
use crate::shell_snapshot::ShellSnapshotFile;
use crate::shell_snapshot::ShellSnapshotSandbox;
pub(super) use codex_protocol::launch_environment::shell::SnapshotSource;

pub(super) fn snapshot_source(
    broker_enabled: bool,
    sandbox: Option<ShellSnapshotSandbox>,
) -> Option<SnapshotSource<ShellSnapshotSandbox>> {
    let revision = CAPTURE_ENV
        .try_with(|env| env.revision())
        .unwrap_or_default();
    SnapshotSource::select(revision, broker_enabled, sandbox)
}

pub(super) fn sandbox_key(sandbox: Option<&ShellSnapshotSandbox>) -> Option<String> {
    let Some(sandbox) = sandbox else {
        return Some(String::new());
    };
    sandbox
        .cache_key()
        .inspect_err(|err| {
            tracing::warn!("Failed to identify shell snapshot sandbox: {err:?}");
        })
        .ok()
}

impl TurnEnvironment {
    pub(super) fn can_reuse_snapshot(
        &self,
        snapshot: &ShellSnapshotFile,
        broker_enabled: bool,
    ) -> bool {
        codex_protocol::launch_environment::shell::snapshot_matches(
            &snapshot.shell_environment_policy == self.shell_environment_policy(),
            broker_enabled,
            || snapshot.is_brokered_for(self.shell_environment_policy()),
        )
    }

    pub(super) fn snapshot_broker_matches(
        &self,
        snapshot: &ShellSnapshotFile,
        broker_enabled: bool,
    ) -> bool {
        !broker_enabled || snapshot.is_brokered_for(self.shell_environment_policy())
    }
}
