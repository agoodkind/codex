//! [ag] Suspend a completed model step with one outstanding built-in question.

use super::Session;
use super::TurnContext;
use crate::session::daemon_recovery::RecordedTurnInput;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::request_user_input::RequestUserInputArgs;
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
    pub args: RequestUserInputArgs,
    pub(in crate::session) verify: bool,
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
            && question.args.is_blocking
            && question.args.auto_resolution_ms.is_none()
            && super::pause_step(context, cancellation, Some((*question).clone())).await
        {
            return;
        }
    }
}

pub(in crate::session) async fn restore(
    session: &Session,
    context: &TurnContext,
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
    let answer = tokio::select! {
        biased;
        () = cancellation.cancelled() => return Err(CodexErr::TurnAborted),
        () = pause(context, cancellation, &question.call_id) => return Err(CodexErr::TurnAborted),
        answer = session.ask_question(context, (*question).clone()) => answer.ok_or(CodexErr::TurnAborted)?,
    };
    let text = serde_json::to_string(&answer).map_err(|_| {
        CodexErr::Fatal("Cannot encode the answer to a transferred question".into())
    })?;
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
