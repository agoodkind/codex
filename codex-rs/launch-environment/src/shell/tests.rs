use super::ExecutorExports;
use super::SnapshotSource;
use std::collections::HashMap;

#[test]
fn ag_only_managed_local_executors_replace_all_exports() {
    let exports = HashMap::from([("PATH".into(), "/tools".into())]);
    let local = ExecutorExports::select(true, false);
    assert_eq!(local.overlay_base(exports.clone()), None);
    for (managed, remote) in [(true, true), (false, true), (false, false)] {
        let executor = ExecutorExports::select(managed, remote);
        assert_eq!(
            executor.overlay_base(exports.clone()).as_ref(),
            Some(&exports)
        );
    }
}

#[test]
fn ag_brokered_snapshots_require_the_requested_sandbox_at_every_revision() {
    for revision in [0, 7] {
        assert_eq!(SnapshotSource::<&str>::select(revision, true, None), None);
        assert_eq!(
            SnapshotSource::select(revision, true, Some("sandbox")),
            Some(SnapshotSource::Capture {
                revision,
                sandbox: Some("sandbox"),
            })
        );
    }
}

#[test]
fn ag_unbrokered_shells_only_reuse_prewarmed_snapshots_without_managed_exports() {
    assert_eq!(
        SnapshotSource::select(0, false, Some("unused")),
        Some(SnapshotSource::Prewarmed)
    );
    assert_eq!(
        SnapshotSource::select(7, false, Some("unused")),
        Some(SnapshotSource::Capture {
            revision: 7,
            sandbox: None,
        })
    );
}

#[test]
fn ag_shell_snapshots_require_compatible_commands_and_policy() {
    use super::allows_snapshot;
    use super::snapshot_matches;

    let login = ["shell".into(), "-lc".into(), "command".into()];
    let non_login = ["shell".into(), "-c".into(), "command".into()];
    assert!(allows_snapshot(true, true, false, &login));
    assert!(!allows_snapshot(true, false, false, &login));
    assert!(!allows_snapshot(true, true, false, &non_login));
    assert!(allows_snapshot(true, false, true, &non_login));
    assert!(!allows_snapshot(true, true, true, &non_login[..2]));

    assert!(!snapshot_matches(false, true, || unreachable!()));
    assert!(snapshot_matches(true, false, || unreachable!()));
    assert!(!snapshot_matches(true, true, || false));
}
