//! [ag] Exercise recovery decisions against persisted turn events.

use super::*;
use codex_protocol::turn_input::NotSubmittedReason;
use codex_protocol::turn_input::StartIfIdleSubmission;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::future::ready;
use std::pin::pin;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;

fn event(payload: serde_json::Value) -> RolloutItem {
    serde_json::from_value(json!({"type":"event_msg", "payload":payload})).expect("turn event")
}

#[test]
fn ag_recovery_checks_latest_turn_before_submission() {
    let mut history = vec![event(json!({"type":"task_started","turn_id":"first"}))];
    assert_eq!(unfinished_turn(&history, "first"), Ok(0));
    history.push(event(json!({"type":"task_complete","turn_id":"first"})));
    assert_eq!(
        unfinished_turn(&history, "first"),
        Err(RecoveryOutcome::Completed)
    );
    history.push(event(json!({"type":"task_started","turn_id":"second"})));
    assert_eq!(
        unfinished_turn(&history, "first"),
        Err(RecoveryOutcome::Superseded)
    );
    history.push(event(
        json!({"type":"turn_aborted","reason":"interrupted","turn_id":"second"}),
    ));
    assert_eq!(
        unfinished_turn(&history, "second"),
        Err(RecoveryOutcome::UserInterrupted)
    );
}

#[test]
fn ag_recovery_rechecks_user_interruption_on_retry() {
    let mut history = vec![event(json!({"type":"task_started","turn_id":"first"}))];
    let mut attempts = 0;
    let outcome = run_ready(retry_recovery(
        || {
            attempts += 1;
            let result = unfinished_turn(&history, "first");
            history.push(event(json!({"type":"turn_aborted","reason":"interrupted"})));
            ready(result.err().unwrap_or(RecoveryOutcome::RetryableFailure))
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
        |_| ready(()),
    ));
    assert_eq!(outcome, RecoveryOutcome::UserInterrupted);
    assert_eq!(attempts, 2);
}

#[test]
fn ag_recovery_stops_retrying_after_success() {
    let mut attempts = 0;
    let result = run_ready(retry_recovery(
        || {
            attempts += 1;
            ready(if attempts == 1 {
                RecoveryOutcome::RetryableFailure
            } else {
                RecoveryOutcome::Started {
                    turn_id: "second".into(),
                }
            })
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
        |_| ready(()),
    ));
    assert_eq!(
        result,
        RecoveryOutcome::Started {
            turn_id: "second".into()
        }
    );
    assert_eq!(attempts, 2);
}

fn run_ready<T>(future: impl Future<Output = T>) -> T {
    let mut context = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut context) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("Recovery must complete with synchronous fixtures"),
    }
}

#[test]
fn ag_recovery_stops_after_configured_retry_delays() {
    let mut attempts = 0;
    let mut delays = Vec::new();
    let outcome = run_ready(retry_recovery(
        || {
            attempts += 1;
            ready(RecoveryOutcome::RetryableFailure)
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
        |delay| {
            delays.push(delay);
            ready(())
        },
    ));
    assert_eq!(attempts, 4);
    assert_eq!(outcome, RecoveryOutcome::RetryableFailure);
    assert_eq!(
        delays,
        [
            Duration::from_millis(100),
            Duration::from_millis(250),
            Duration::from_millis(500),
        ]
    );
}

#[test]
fn ag_question_recovery_retries_only_a_busy_turn() {
    assert_eq!(
        restored_question_outcome(StartIfIdleSubmission::NotSubmitted {
            reason: NotSubmittedReason::NotIdle,
        }),
        RecoveryOutcome::RetryableFailure
    );
    assert_eq!(
        restored_question_outcome(StartIfIdleSubmission::NotSubmitted {
            reason: NotSubmittedReason::ServerDraining,
        }),
        RecoveryOutcome::Superseded
    );
    assert_eq!(
        restored_question_outcome(StartIfIdleSubmission::Started {
            turn_id: "restored".into(),
            root_turn_id: "root".into(),
            user_item_uuid: None,
        }),
        RecoveryOutcome::Started {
            turn_id: "restored".into(),
        }
    );
}
