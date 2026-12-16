//! [ag] Suspend a completed model step with one outstanding built-in question.

use super::Session;
use super::TurnContext;
use crate::session::TurnEnvironment;
use crate::session::daemon_recovery::RecordedTurnInput;
use codex_protocol::config_types::ApprovalsReviewer;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::models::PermissionProfile;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::protocol::AskForApproval;
use codex_protocol::request_permissions::RequestPermissionsEvent;
use codex_protocol::request_user_input::RequestUserInputArgs;
use codex_utils_path_uri::PathUri;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub id: Uuid,
    pub turn_id: String,
    pub call_id: String,
    #[serde(flatten)]
    pub action: PendingAction,
}

// [ag] Preserve the original private question representation for earlier peers.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PendingAction {
    Command {
        command: Box<codex_protocol::approvals::ExecApprovalRequestEvent>,
        policy: Box<ReviewPolicy>,
        launch: Box<super::command::Launch>,
    },
    Input {
        args: RequestUserInputArgs,
        verify: bool,
    },
    Permissions {
        permissions: Box<RequestPermissionsEvent>,
        policy: Box<ReviewPolicy>,
    },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewPolicy {
    id: String,
    cwd: PathUri,
    roots: Vec<PathUri>,
    profile: PermissionProfile,
    approval: AskForApproval,
    reviewer: ApprovalsReviewer,
}

impl ReviewPolicy {
    pub(in crate::session) fn from_step(
        step: &crate::session::step_context::StepContext,
        environment: &TurnEnvironment,
    ) -> Self {
        Self {
            approval: step.settings.approval_policy(),
            reviewer: step.settings.approvals_reviewer(),
            ..Self::capture(&step.turn, environment)
        }
    }

    pub(in crate::session) fn current(&self, session: &Session, context: &TurnContext) -> bool {
        session
            .services
            .turn_environments
            .snapshot_now()
            .single_local_environment()
            .is_some_and(|environment| self.matches(context, environment))
    }
    pub(in crate::session) fn capture(
        context: &TurnContext,
        environment: &TurnEnvironment,
    ) -> Self {
        let settings = context.next_step_settings.load();
        Self {
            id: environment.selection.environment_id.clone(),
            cwd: environment.cwd().clone(),
            roots: environment.workspace_roots().to_vec(),
            profile: environment.permission_profile().clone(),
            approval: settings.approval_policy(),
            reviewer: settings.approvals_reviewer(),
        }
    }

    fn matches(&self, context: &TurnContext, environment: &TurnEnvironment) -> bool {
        !environment.environment().is_remote()
            && context.granted_permissions(&self.id).is_none()
            && !context.strict_auto_review_enabled()
            && *self == Self::capture(context, environment)
    }
}

impl PendingQuestion {
    pub fn transferable(&self) -> bool {
        match &self.action {
            PendingAction::Command {
                command, policy, ..
            } => {
                command.call_id == self.call_id
                    && command.turn_id == self.turn_id
                    && command.environment_id.as_ref() == Some(&policy.id)
                    && command.cwd == policy.cwd.clone().into()
                    && command.approval_id.is_none()
                    && command.network_approval_context.is_none()
                    && command.additional_permissions.is_none()
            }
            PendingAction::Input { args, .. } => {
                args.is_blocking && args.auto_resolution_ms.is_none()
            }
            PendingAction::Permissions {
                permissions,
                policy,
            } => {
                permissions.call_id == self.call_id
                    && permissions.turn_id == self.turn_id
                    && permissions.environment_id.as_ref() == Some(&policy.id)
                    && permissions.cwd.as_ref() == Some(&policy.cwd.clone().into())
            }
        }
    }

    pub(in crate::session) fn check_policy(
        &self,
        session: &Session,
        context: &TurnContext,
    ) -> bool {
        match &self.action {
            PendingAction::Input { .. } => true,
            PendingAction::Permissions { policy, .. } | PendingAction::Command { policy, .. } => {
                policy.current(session, context)
            }
        }
    }
}

#[derive(Default)]
struct QuestionUpdate {
    changed: Notify,
    transferred: Arc<AtomicBool>,
}

pub(in crate::session) fn transferred(context: &TurnContext) -> Arc<AtomicBool> {
    Arc::clone(
        &context
            .extension_data
            .get_or_init(QuestionUpdate::default)
            .transferred,
    )
}

pub(super) fn mark_transferred(context: &TurnContext) {
    transferred(context).store(true, Ordering::Release);
    if let Some(retired) = context.extension_data.get::<super::command::Retired>() {
        retired.0.cancel();
    }
}

pub(super) fn wake(context: &TurnContext) {
    context
        .extension_data
        .get_or_init(QuestionUpdate::default)
        .changed
        .notify_one();
}

pub(in crate::session) fn publish(context: &TurnContext, question: PendingQuestion) {
    context.extension_data.insert(question);
    wake(context);
}

// [ag] Registering the question and requesting the update can happen in either order.
pub(in crate::session) async fn pause(
    context: &TurnContext,
    cancellation: &CancellationToken,
    call_id: &str,
) {
    let updates = context.extension_data.get_or_init(QuestionUpdate::default);
    loop {
        updates.changed.notified().await;
        if let Some(question) = context.extension_data.get::<PendingQuestion>()
            && question.call_id == call_id
            && question.turn_id == context.sub_id
            && question.transferable()
            && super::pause_step(context, cancellation, Some((*question).clone())).await
        {
            return;
        }
    }
}

pub(in crate::session) async fn restore(
    session: &Arc<Session>,
    context: &Arc<TurnContext>,
    cancellation: &CancellationToken,
) -> CodexResult<()> {
    let Some(question) = session
        .services
        .thread_extension_data
        .remove::<PendingQuestion>()
    else {
        return Ok(());
    };
    if question.turn_id != context.sub_id {
        return Err(CodexErr::Fatal(
            "Transferred question belongs to another turn".into(),
        ));
    }
    context.extension_data.get_or_init(|| RecordedTurnInput);
    if !question.check_policy(session, context) {
        return Err(CodexErr::Fatal(
            "The execution policy changed during approval".into(),
        ));
    }
    let answer = async {
        match &question.action {
            PendingAction::Command { launch, .. } => {
                return super::command::restore(session, context, cancellation, &question, launch)
                    .await;
            }
            PendingAction::Input { .. } => {
                let answer = session
                    .ask_question(context, (*question).clone())
                    .await
                    .ok_or(CodexErr::TurnAborted)?;
                serde_json::to_string(&answer)
            }
            PendingAction::Permissions {
                permissions,
                policy,
            } => {
                let environment = session
                    .services
                    .turn_environments
                    .snapshot_now()
                    .single_local_environment()
                    .cloned()
                    .ok_or(CodexErr::TurnAborted)?;
                let answer = session
                    .ask_permissions(
                        context,
                        environment,
                        question.id,
                        (**permissions).clone(),
                        cancellation.clone(),
                        (**policy).clone(),
                        true,
                    )
                    .await
                    .ok_or(CodexErr::TurnAborted)?;
                serde_json::to_string(&answer)
            }
        }
        .map_err(|_| CodexErr::Fatal("Cannot encode the answer to a transferred request".into()))
    };
    let text = tokio::select! {
        biased;
        () = cancellation.cancelled() => return Err(CodexErr::TurnAborted),
        () = pause(context, cancellation, &question.call_id) => return Err(CodexErr::TurnAborted),
        result = answer => result?,
    };
    let result = ResponseInputItem::FunctionCallOutput {
        call_id: question.call_id.clone(),
        output: FunctionCallOutputPayload::from_text(text),
    };
    session
        .record_conversation_items(
            context,
            &context.capture_current_model_info(),
            &[result.into()],
        )
        .await;
    Ok(())
}
