use super::PassOutcome;
use super::ReclamationPass;
use std::time::Duration;

pub(super) const IDLE_INTERVAL: Duration = Duration::from_secs(60);
const ACTIVE_INTERVAL: Duration = Duration::from_millis(50);
const CONTENTION_INTERVAL: Duration = Duration::from_millis(500);
pub(super) const BATCH_PAGES: u32 = 64;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReclamationState {
    pub(super) batch_pages: u32,
    stalled_passes: u32,
}

impl Default for ReclamationState {
    fn default() -> Self {
        Self {
            batch_pages: BATCH_PAGES,
            stalled_passes: 0,
        }
    }
}

impl ReclamationState {
    pub(super) fn retry_after(&mut self, result: &anyhow::Result<ReclamationPass>) -> Duration {
        if let Ok(pass) = result
            && pass.outcome == PassOutcome::Interrupted
            && pass.pages == 0
        {
            self.stalled_passes = self.stalled_passes.saturating_add(1);
            self.batch_pages = (self.batch_pages / 2).max(1);

            // exponentially backoffs from CONTENTION_INTERVAL to IDLE_INTERVAL (500ms -> 60s)
            return (CONTENTION_INTERVAL * (1 << (self.stalled_passes - 1).min(7)))
                .min(IDLE_INTERVAL);
        }

        // Keep the smaller batch after progress; growing it would repeat the stall.
        self.stalled_passes = 0;
        match result {
            Ok(pass) => match pass.outcome {
                PassOutcome::Idle | PassOutcome::Shutdown => IDLE_INTERVAL,
                PassOutcome::Active | PassOutcome::Interrupted => ACTIVE_INTERVAL,
                PassOutcome::Contended => CONTENTION_INTERVAL,
            },
            Err(_) => IDLE_INTERVAL,
        }
    }
}
