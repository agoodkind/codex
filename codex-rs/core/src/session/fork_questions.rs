//! [ag] Preserve prompt identity when the next daemon resumes a question.

use super::turn_suspension::question;
use super::turn_suspension::question::ReviewPolicy;
use super::*;

impl Session {
    pub(super) async fn send_legacy_event(&self, event: Event) {
        if codex_question_policy::is_legacy_question(&event.msg) {
            self.deliver_event_raw(event).await;
        } else {
            self.send_event_raw(event).await;
        }
    }
}

pub(super) fn bind_command(
    turn: &TurnContext,
    proposing_command: bool,
    request: &mut ExecApprovalRequestEvent,
) -> Result<Option<PendingQuestion>, ()> {
    if proposing_command && request.starts_command() {
        pending_command::bind(turn, request)
    } else {
        Ok(None)
    }
}

pub(super) fn record_command_decision(
    turn: &TurnContext,
    approval_id: &str,
    decision: &ReviewDecision,
) {
    if codex_question_policy::approves_command(decision) {
        pending_command::accepted(turn, approval_id);
    }
}

pub(super) struct PermissionPrompt {
    pub(super) id: Uuid,
    pub(super) event: RequestPermissionsEvent,
    policy: ReviewPolicy,
    restored: bool,
}

impl PermissionPrompt {
    pub(super) fn new(
        step: &StepContext,
        environment: &TurnEnvironment,
        event: RequestPermissionsEvent,
    ) -> Self {
        Self {
            policy: ReviewPolicy::from_step(step, environment),
            id: Uuid::new_v4(),
            event,
            restored: false,
        }
    }

    pub(super) fn restored(id: Uuid, event: RequestPermissionsEvent, policy: ReviewPolicy) -> Self {
        Self {
            id,
            event,
            policy,
            restored: true,
        }
    }

    pub(super) fn restored_policy(&self) -> Option<ReviewPolicy> {
        self.restored.then(|| self.policy.clone())
    }

    pub(super) async fn send(mut self, session: &Session, turn: &TurnContext) {
        self.event.reply_id = Some(self.id);
        session
            .send_event(turn, EventMsg::RequestPermissions(self.event.clone()))
            .await;
        question::publish(
            turn,
            PendingQuestion {
                id: self.id,
                call_id: self.event.call_id.clone(),
                turn_id: self.event.turn_id.clone(),
                action: PendingAction::Permissions {
                    permissions: Box::new(self.event),
                    policy: Box::new(self.policy),
                },
            },
        );
    }
}

impl PendingRequestPermissions {
    pub(super) fn policy_current(&self, session: &Session) -> bool {
        self.restored_policy
            .as_ref()
            .is_none_or(|policy| policy.current(session, &self.turn_context))
    }
}

/// Only an unanswered input request can wait for an answer after history recovery.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UpdateQuestion {
    pub turn_id: String,
    pub call_id: String,
    pub id: Uuid,
    args: RequestUserInputArgs,
    verify: bool,
}

impl UpdateQuestion {
    pub(super) fn pending(&self, turn: &str) -> Option<PendingQuestion> {
        if self.turn_id != turn || !codex_question_policy::can_transfer_input(&self.args) {
            return None;
        }
        Some(PendingQuestion {
            turn_id: self.turn_id.clone(),
            id: self.id,
            call_id: self.call_id.clone(),
            action: PendingAction::Input {
                args: self.args.clone(),
                verify: self.verify,
            },
        })
    }
}

impl crate::CodexThread {
    pub async fn pending_update_question(&self) -> Option<UpdateQuestion> {
        let active = self.session.active_turn.lock().await;
        let active = active.as_ref()?;
        let context = &active.running()?.turn_context;
        let question = context.extension_data.get::<PendingQuestion>()?;
        if question.turn_id != context.sub_id
            || !active.prompts.questions.contains_only(question.id)
            || !question.transferable()
        {
            return None;
        }
        let (_, args, verify) = question.input_parts()?;
        Some(UpdateQuestion {
            turn_id: question.turn_id.clone(),
            call_id: question.call_id.clone(),
            id: question.id,
            args,
            verify,
        })
    }
}

impl PendingQuestion {
    pub(super) fn input(
        turn: &TurnContext,
        call_id: String,
        args: RequestUserInputArgs,
        verify: bool,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            turn_id: turn.sub_id.clone(),
            call_id,
            action: PendingAction::Input { args, verify },
        }
    }

    pub(super) fn input_parts(&self) -> Option<(String, RequestUserInputArgs, bool)> {
        let PendingAction::Input { args, verify } = &self.action else {
            return None;
        };
        Some((self.call_id.clone(), args.clone(), *verify))
    }
}
