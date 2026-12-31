//! [ag] Bind the turn to one environment revision before asynchronous startup work.

use super::TurnContext;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::task::task_tracker::TaskTrackerToken;

pub(crate) struct RecoveryEnvironment {
    pub(crate) environment: EnvironmentSnapshot,
    pub(crate) decision: watch::Receiver<bool>,
    pub(crate) _pending: TaskTrackerToken,
}

pub(super) struct TurnLaunch {
    environment: EnvironmentSnapshot,
    recovery: Option<Arc<RecoveryEnvironment>>,
}

impl TurnLaunch {
    pub(super) fn capture(recovery: Option<Arc<RecoveryEnvironment>>) -> Self {
        let environment = match &recovery {
            Some(saved) => saved.environment.clone(),
            None => EnvironmentSnapshot::current(),
        };
        Self {
            environment,
            recovery,
        }
    }

    pub(super) fn bind(self, turn: &mut TurnContext) {
        turn.launch_environment = self.environment;
        if let Some(recovery) = self.recovery {
            turn.extension_data.insert_arc(recovery);
        }
    }
}
