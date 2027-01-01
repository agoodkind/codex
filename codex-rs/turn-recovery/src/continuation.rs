//! [ag] Retry recovery with a caller-provided wait and classify the final result.

use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_protocol::turn_input::NotSubmittedReason;
use codex_protocol::turn_input::StartIfIdleSubmission;
use std::time::Duration;

use super::RecoveryOutcome;

const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
];

pub async fn retry_recovery<T, Attempt, Wait>(
    mut attempt: impl FnMut() -> Attempt,
    should_retry: impl Fn(&T) -> bool,
    mut wait: impl FnMut(Duration) -> Wait,
) -> T
where
    Attempt: Future<Output = T>,
    Wait: Future<Output = ()>,
{
    for delay in RETRY_DELAYS {
        let outcome = attempt().await;
        if !should_retry(&outcome) {
            return outcome;
        }
        wait(delay).await;
    }
    attempt().await
}

/// A declined question restoration cannot start a replacement turn.
pub fn restored_question_outcome(submission: StartIfIdleSubmission) -> RecoveryOutcome {
    match submission {
        StartIfIdleSubmission::Started { turn_id, .. } => RecoveryOutcome::Started { turn_id },
        StartIfIdleSubmission::NotSubmitted {
            reason: NotSubmittedReason::NotIdle,
        } => RecoveryOutcome::RetryableFailure,
        StartIfIdleSubmission::NotSubmitted { .. } => RecoveryOutcome::Superseded,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ContinuationStatus<'a> {
    Started { turn_id: &'a str },
    Failed,
    Skipped,
}

pub struct ContinuationReport<'a> {
    pub status: ContinuationStatus<'a>,
    pub record_interruption: bool,
}

pub fn continuation_report<'a>(
    outcome: &'a RecoveryOutcome,
    saved: &InterruptedTurn,
) -> ContinuationReport<'a> {
    let status = match outcome {
        RecoveryOutcome::Started { turn_id } => ContinuationStatus::Started { turn_id },
        RecoveryOutcome::RetryableFailure | RecoveryOutcome::PermanentFailure => {
            ContinuationStatus::Failed
        }
        _ => ContinuationStatus::Skipped,
    };
    let record_interruption = saved.upgrade.is_some()
        && matches!(
            outcome,
            RecoveryOutcome::Ineligible | RecoveryOutcome::PermanentFailure
        );
    ContinuationReport {
        status,
        record_interruption,
    }
}
