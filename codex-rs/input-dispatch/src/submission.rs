//! [ag] Bind a submission to its intended turn before the server changes.

use super::Backend;
use super::Source;

#[cfg(test)]
mod tests;

pub trait Submission: Backend {
    fn is_agent_turn_running(&self) -> bool;
    fn is_running_or_admitted(&self) -> bool;
    fn handoff_turn_id(&self) -> Option<&str>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Queue,
    Steer(String),
}

impl Route {
    /// A delayed steer could affect a different turn. Return it to the editor instead.
    pub fn restore_when_blocked(&self) -> bool {
        matches!(self, Self::Steer(_))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MissingTurn;

pub fn route(
    state: &dyn Submission,
    source: Source,
    continuation: Option<&str>,
) -> Result<Route, MissingTurn> {
    // The server can reject a stale retry only if it receives the original target.
    if let Some(target) = continuation
        && state.is_user_turn_pending_or_running()
    {
        return Ok(Route::Steer(target.to_owned()));
    }
    if !state.server_retiring() {
        return Ok(Route::Direct);
    }
    match source {
        Source::DirectEnter if !state.is_running_or_admitted() => Ok(Route::Direct),
        Source::DirectEnter | Source::QuestionAnswer => {
            let turn = state.handoff_turn_id().ok_or(MissingTurn)?;
            Ok(Route::Steer(turn.to_owned()))
        }
        Source::Prompt | Source::InlinePlan | Source::StartupPrompt => {
            if state.queues_locally() {
                Ok(Route::Direct)
            } else {
                Ok(Route::Queue)
            }
        }
        Source::SafetyRecourse => Ok(Route::Direct),
    }
}

pub fn blocked(state: &dyn Submission, source: Source) -> bool {
    let answering = source == Source::QuestionAnswer && state.is_agent_turn_running();
    state.workspace_pending() || (state.daemon_updating() && !answering)
}
