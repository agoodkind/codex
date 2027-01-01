use super::*;

#[test]
fn ag_background_restart_respects_focus_return_and_postponement() {
    let start = Instant::now();
    let mut countdown = Countdown::start(start);
    let background = countdown.poll(start, false);
    assert_eq!(background.next_step(None::<u8>), NextStep::Snapshot);
    assert_eq!(background.notice(false, false), Notice::Hidden);

    let regained = start + QUIET;
    let focused = countdown.poll(regained, true);
    assert_eq!(
        focused.notice(true, true),
        Notice::Countdown {
            remaining: QUIET.as_secs(),
            wake_at: regained + POLL_INTERVAL,
        }
    );
    assert_eq!(focused.next_step(Some(1)), NextStep::Prepare(1));
    assert_eq!(
        countdown
            .poll(regained + Duration::from_secs(4), true)
            .next_step(None::<u8>),
        NextStep::Wait
    );
    let later = regained + QUIET;
    let elapsed = countdown.poll(later, true);
    assert_eq!(elapsed.next_step(None::<u8>), NextStep::Snapshot);
    assert_eq!(elapsed.notice(true, true), Notice::Waiting);
    assert_eq!(elapsed.notice(true, false), Notice::Keep);

    assert!(countdown.input(Input::Postpone, later));
    countdown.input(Input::FocusLost, later);
    let postponed = countdown.poll(later + Duration::from_secs(14 * 60), false);
    assert_eq!(postponed.status, Status::Postponed);
    assert_eq!(postponed.next_step(Some(1)), NextStep::Wait);
    assert_eq!(
        countdown
            .poll(later + POSTPONEMENT, false)
            .next_step(None::<u8>),
        NextStep::Snapshot
    );
}

#[test]
fn ag_restart_waits_for_terminal_edits_and_throttles_repeated_saves() {
    let mut state = TerminalState {
        local_daemon: true,
        offline: false,
        read_only: false,
        in_dot_room: false,
        overlay_blocks_restart: false,
        selecting_transcript: false,
        editing_externally: false,
    };
    assert!(state.allows_restart());
    state.read_only = true;
    assert!(!state.allows_restart());
    state.offline = true;
    assert!(state.allows_restart());
    state.editing_externally = true;
    assert!(!state.allows_restart());
    state.editing_externally = false;
    state.overlay_blocks_restart = true;
    assert!(!state.allows_restart());

    let now = Instant::now();
    assert!(can_request_save(1, None, now));
    assert!(!can_request_save(1, Some((1, now)), now));
    assert!(can_request_save(2, Some((1, now)), now));
    assert!(can_request_save(1, Some((1, now)), now + POLL_INTERVAL));
}

#[test]
fn ag_restart_saves_the_active_chat_before_parked_drafts() {
    let target = |temporary, active_saved| {
        persistence_target(
            1,
            temporary,
            active_saved,
            [(1, false), (2, true), (3, false), (4, false)].into_iter(),
            |saved| saved,
            |id| {
                if id == 3 {
                    ParkedInput::Empty
                } else {
                    ParkedInput::Pending
                }
            },
        )
    };
    assert_eq!(target(false, false), Some(1));
    assert_eq!(target(false, true), Some(4));
    assert_eq!(target(true, false), Some(4));
}

#[test]
fn ag_restart_preserves_a_parked_draft_while_the_store_is_busy() {
    let target = |busy| {
        persistence_target(
            1,
            false,
            true,
            [(2, false)].into_iter(),
            |saved| saved,
            |_| {
                if busy {
                    ParkedInput::Busy
                } else {
                    ParkedInput::Empty
                }
            },
        )
    };
    assert_eq!(target(true), Some(2));
    assert_eq!(target(false), None);
}

#[test]
fn ag_restart_only_restores_answers_for_the_original_request_and_questions() {
    let questions = |thread, request, question, answers| Form {
        key: (thread, request),
        fields: [question],
        answers,
    };
    let saved = || questions(1, 2, "Choose a path", 1);
    assert!(saved().can_restore(saved(), 0));
    assert!(!saved().can_restore(saved(), 1));
    assert!(!questions(0, 2, "Choose a path", 1).can_restore(saved(), 0));
    assert!(!questions(1, 0, "Choose a path", 1).can_restore(saved(), 0));
    assert!(!questions(1, 2, "Choose a branch", 1).can_restore(saved(), 0));
    assert!(!questions(1, 2, "Choose a path", 2).can_restore(saved(), 0));
    assert!(can_replay_form(false, false, false));
    assert!(!can_replay_form(true, false, false));
    assert!(!can_replay_form(false, true, false));
    assert!(!can_replay_form(false, false, true));
}

#[test]
fn ag_restart_checks_mcp_server_and_field_order() {
    let form = |server, fields: [&str; 2]| Form {
        key: (1, 2, server),
        fields: fields.map(str::to_owned),
        answers: 2,
    };
    let saved = || form("original", ["title", "body"]);
    assert!(saved().can_restore(saved(), 1));
    assert!(!form("other", ["title", "body"]).can_restore(saved(), 1));
    assert!(!form("original", ["body", "title"]).can_restore(saved(), 1));
}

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

#[test]
fn ag_startup_restores_draft_but_does_not_flush_paste_into_an_open_panel() {
    let mut readiness = crate::StartupInputReadiness {
        app_events_pending: false,
        protected_request_queued: false,
        protected_request_pending: false,
        active_view: true,
        widget_protected_request_pending: false,
    };
    assert!(readiness.can_restore_draft());
    assert!(!readiness.can_flush_paste());
    readiness.active_view = false;
    assert!(readiness.can_flush_paste());
    readiness.protected_request_queued = true;
    assert!(!readiness.can_restore_draft());
    assert!(!readiness.can_flush_paste());
}

#[test]
fn ag_restart_counts_overlapping_daemon_and_terminal_pauses_once() {
    assert_eq!(
        crate::interruption_duration(Some(60), 110, Some(10), Some(80)),
        Some(100)
    );
    assert_eq!(
        crate::interruption_duration(Some(60), 110, None, Some(80)),
        Some(80)
    );
    assert_eq!(
        crate::interruption_duration(Some(60), 110, None, None),
        Some(50)
    );
    assert_eq!(
        crate::interruption_duration(Some(120), 110, Some(10), Some(80)),
        Some(80)
    );
}
