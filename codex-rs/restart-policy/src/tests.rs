use super::*;

#[test]
fn ag_restoring_input_and_saving_a_restart_snapshot_have_independent_requirements() {
    let mut state = Readiness {
        can_read_terminal: false,
        draw_only: false,
        startup_input_blocked: false,
        has_pending_app_events: false,
        waiting_for_initial_session_configured: false,
        pending_draft: false,
    };
    assert!(!state.accepts_input(false));
    assert!(!state.can_snapshot(false, false));

    state.can_read_terminal = true;
    assert!(state.accepts_input(false));
    assert!(!state.accepts_input(true));
    state.draw_only = true;
    assert!(!state.accepts_input(false));
    state.draw_only = false;
    state.startup_input_blocked = true;
    assert!(!state.accepts_input(false));
    assert!(state.can_snapshot(false, false));

    state.startup_input_blocked = false;
    assert!(!state.can_snapshot(true, false));
    assert!(!state.can_snapshot(false, true));
    state.has_pending_app_events = true;
    assert!(!state.can_snapshot(false, false));
    state.has_pending_app_events = false;
    state.waiting_for_initial_session_configured = true;
    assert!(!state.can_snapshot(false, false));
    state.waiting_for_initial_session_configured = false;
    state.pending_draft = true;
    assert!(!state.can_snapshot(false, false));
    assert!(state.accepts_input(false));
}

#[test]
fn ag_restart_wakes_at_the_deadline_and_counts_whole_milliseconds() {
    let start = Instant::now();
    let deadline = start + QUIET;
    let mut timer = Countdown::start(start);
    let first = timer.poll(start, true);
    assert_eq!(
        first.status,
        Status::Counting {
            wake_at: start + POLL_INTERVAL
        }
    );

    let last = timer.poll(deadline - Duration::from_millis(1), true);
    assert_eq!(last.remaining, 1);
    assert_eq!(last.status, Status::Counting { wake_at: deadline });
    let fraction = timer.poll(deadline - Duration::from_micros(999), true);
    assert_eq!(fraction.status, Status::Ready);
}

#[test]
fn ag_repeated_postponement_does_not_extend_the_delay() {
    let start = Instant::now();
    let mut timer = Countdown::start(start);
    assert!(timer.input(Input::Postpone, start));
    assert!(!timer.input(Input::Postpone, start + QUIET));
    let deadline = start + POSTPONEMENT;
    assert_eq!(
        timer
            .poll(deadline - Duration::from_micros(1), false)
            .status,
        Status::Postponed
    );
    assert_eq!(timer.poll(deadline, false).status, Status::Ready);
    assert_eq!(timer.poll(deadline, true).remaining, QUIET.as_secs());
}
