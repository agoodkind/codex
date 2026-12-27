//! [ag] Exercise recovery decisions against persisted turn events.

use super::*;
use pretty_assertions::assert_eq;
use serde_json::json;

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

#[tokio::test(start_paused = true)]
async fn ag_recovery_rechecks_user_interruption_on_retry() {
    let mut history = vec![event(json!({"type":"task_started","turn_id":"first"}))];
    let mut attempts = 0;
    let outcome = retry_recovery(
        || {
            attempts += 1;
            let result = unfinished_turn(&history, "first");
            history.push(event(json!({"type":"turn_aborted","reason":"interrupted"})));
            std::future::ready(result.err().unwrap_or(RecoveryOutcome::RetryableFailure))
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
    )
    .await;
    assert_eq!(outcome, RecoveryOutcome::UserInterrupted);
    assert_eq!(attempts, 2);
}

#[tokio::test(start_paused = true)]
async fn ag_recovery_stops_retrying_after_success() {
    let mut attempts = 0;
    let result = retry_recovery(
        || {
            attempts += 1;
            std::future::ready(if attempts == 1 {
                RecoveryOutcome::RetryableFailure
            } else {
                RecoveryOutcome::Started {
                    turn_id: "second".into(),
                }
            })
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
    )
    .await;
    assert_eq!(
        result,
        RecoveryOutcome::Started {
            turn_id: "second".into()
        }
    );
    assert_eq!(attempts, 2);
}
