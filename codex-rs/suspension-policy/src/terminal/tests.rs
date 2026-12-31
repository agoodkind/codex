use super::*;

#[test]
fn ag_terminal_requires_both_final_events_and_a_finished_call() {
    let ready = Terminal {
        exited: true,
        exit_published: true,
        output_closed: true,
        initial_call_active: false,
        network_approval: false,
    };
    assert!(ready.can_transfer());
    for busy in [
        Terminal {
            exited: false,
            ..ready
        },
        Terminal {
            exit_published: false,
            ..ready
        },
        Terminal {
            output_closed: false,
            ..ready
        },
        Terminal {
            initial_call_active: true,
            ..ready
        },
        Terminal {
            network_approval: true,
            ..ready
        },
    ] {
        assert!(!busy.can_transfer());
    }
}

#[test]
fn ag_a_new_process_or_poll_invalidates_the_terminal_copy() {
    let mut snapshot = Snapshot::default();
    let original = Arc::new(1);
    let replacement = Arc::new(1);
    snapshot.begin(false);
    let live = || [(1000, &original)].into_iter();
    assert!(!snapshot.can_commit(live()));
    snapshot.record(HashMap::from([(1000, Arc::downgrade(&original))]));
    assert!(snapshot.can_commit(live()));
    assert!(!snapshot.can_commit([(1000, &replacement)].into_iter()));
    assert!(!snapshot.can_commit([].into_iter()));
    snapshot.invalidate();
    assert!(!snapshot.can_commit(live()));
    snapshot.begin(true);
    assert!(snapshot.can_commit([].into_iter()));
    snapshot.commit();
    assert!(!snapshot.can_commit([].into_iter()));
    assert!(!snapshot.can_capture(0, 1));
}

#[test]
fn ag_terminal_restore_rejects_oversize_duplicate_and_reserved_ids() {
    let snapshot = Snapshot::<()>::default();
    let accepts = |ids: [i32; 2]| snapshot.can_restore(1, 3, ids.into_iter(), |id| id == 1234);
    assert!(accepts([1_000, 99_999]));
    assert!(!accepts([999, 2_000]));
    assert!(!accepts([1_000, 100_000]));
    assert!(!accepts([1_000, 1_000]));
    assert!(!accepts([1_000, 1_234]));
    assert!(!snapshot.can_restore(2, 3, [1000, 1001].into_iter(), |_| false));
    assert!(valid_frame(MAX_COMMAND_BYTES));
    assert!(!valid_frame(MAX_COMMAND_BYTES + 1));
}
