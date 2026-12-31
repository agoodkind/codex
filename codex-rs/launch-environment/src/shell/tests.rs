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
