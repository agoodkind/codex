//! [ag] Preserve a question's RPC identity and register its reply before releasing buffered input.

use crate::outgoing_message::ClientRequestResult;
use crate::outgoing_message::OutgoingMessageSender;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::PermissionsRequestApprovalParams;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::ServerRequestPayload;
use codex_core::CodexThread;
use codex_core::PendingAction;
use codex_core::PendingQuestion;
use codex_protocol::ThreadId;
use codex_protocol::request_user_input::RequestUserInputEvent;
use std::sync::Mutex;
use std::sync::PoisonError;
use tokio::sync::oneshot;
use uuid::Uuid;

pub(crate) fn id(thread: ThreadId, question: Uuid) -> RequestId {
    RequestId::String(format!("question:{thread}:{question}"))
}

pub(super) fn thread(id: &RequestId) -> Option<ThreadId> {
    let RequestId::String(id) = id else {
        return None;
    };
    let (thread, question) = id.strip_prefix("question:")?.split_once(':')?;
    Uuid::parse_str(question).ok()?;
    ThreadId::from_string(thread).ok()
}

pub(super) fn destination(message: &JSONRPCMessage) -> Option<ThreadId> {
    match message {
        JSONRPCMessage::Response(response) => thread(&response.id),
        JSONRPCMessage::Error(error) => thread(&error.id),
        _ => None,
    }
}

pub(super) async fn pending(
    outgoing: &OutgoingMessageSender,
    thread: ThreadId,
    question: &PendingQuestion,
) -> bool {
    let requests = outgoing.pending_requests_for_thread(thread).await;
    match (requests.as_slice(), &question.action) {
        (
            [ServerRequest::ToolRequestUserInput { request_id, params }],
            PendingAction::Input { .. },
        ) => {
            *request_id == id(thread, question.id)
                && params.is_blocking
                && params.turn_id == question.turn_id
                && params.item_id == question.call_id
        }
        (
            [ServerRequest::PermissionsRequestApproval { request_id, params }],
            PendingAction::Permissions { permissions, .. },
        ) => {
            *request_id == id(thread, question.id)
                && params.turn_id == question.turn_id
                && params.item_id == question.call_id
                && params.started_at_ms == permissions.started_at_ms
                && params.permissions == permissions.permissions.clone().into()
        }
        (
            [ServerRequest::CommandExecutionRequestApproval { request_id, params }],
            PendingAction::Command { command, .. },
        ) => {
            *request_id == id(thread, question.id)
                && params.item_id == question.call_id
                && params.turn_id == question.turn_id
                && params.started_at_ms == command.started_at_ms
                && params.approval_id.is_none()
                && params.network_approval_context.is_none()
        }
        _ => false,
    }
}

struct Restored {
    id: RequestId,
    turn: String,
    receiver: Mutex<Option<oneshot::Receiver<ClientRequestResult>>>,
}

pub(super) async fn stage(
    outgoing: &OutgoingMessageSender,
    chat: &CodexThread,
    question: &PendingQuestion,
) -> anyhow::Result<()> {
    let thread = chat.startup_metadata().thread_id;
    let payload = match &question.action {
        PendingAction::Command { command, .. } => crate::bespoke_event_handling::command_payload(
            thread,
            (**command).clone(),
            command.cwd.clone().try_into()?,
        ),
        PendingAction::Input { args, .. } => crate::bespoke_event_handling::question_payload(
            thread,
            RequestUserInputEvent {
                reply_id: Some(question.id),
                turn_id: question.turn_id.clone(),
                call_id: question.call_id.clone(),
                questions: args.questions.clone(),
                is_blocking: args.is_blocking,
                auto_resolution_ms: args.auto_resolution_ms,
            },
        ),
        PendingAction::Permissions { permissions, .. } => {
            ServerRequestPayload::PermissionsRequestApproval(PermissionsRequestApprovalParams {
                thread_id: thread.to_string(),
                turn_id: question.turn_id.clone(),
                item_id: question.call_id.clone(),
                environment_id: permissions.environment_id.clone(),
                started_at_ms: permissions.started_at_ms,
                cwd: permissions
                    .cwd
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("Missing permission workspace"))?,
                reason: permissions.reason.clone(),
                permissions: permissions.permissions.clone().into(),
            })
        }
    };
    // Existing clients still display this request. Reconnecting clients use normal replay.
    let (id, receiver) = outgoing
        .send_with_id(Some(&[]), payload, Some(thread), id(thread, question.id))
        .await;
    chat.thread_extension_data().insert(Restored {
        id,
        turn: question.turn_id.clone(),
        receiver: Mutex::new(Some(receiver)),
    });
    chat.thread_extension_data().insert(question.clone());
    Ok(())
}

pub(crate) fn restoring(chat: &CodexThread, turn: &str) -> bool {
    chat.thread_extension_data()
        .get::<Restored>()
        .is_some_and(|state| state.turn == turn)
}

pub(crate) fn take(
    chat: &CodexThread,
    id: &RequestId,
) -> Option<oneshot::Receiver<ClientRequestResult>> {
    let state = chat.thread_extension_data().get::<Restored>()?;
    if state.id != *id {
        return None;
    }
    chat.thread_extension_data().remove::<Restored>();
    state
        .receiver
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

// [ag] A client can close after submitting its answer. A private receipt does not
// require that client to keep its connection open until the new owner starts.
#[cfg(unix)]
pub(super) async fn forward(
    path: &std::path::Path,
    message: &JSONRPCMessage,
) -> anyhow::Result<()> {
    let id = Uuid::now_v7();
    let payload = serde_json::to_vec(message)?;
    codex_app_server_transport::send_turn_snapshot(path, id, &payload).await?;
    let result = super::bridge::command(path, format!("transfer:answer:{id}")).await?;
    anyhow::ensure!(
        result == "accepted",
        "The new owner did not confirm a transferred answer"
    );
    Ok(())
}

#[cfg(unix)]
pub(super) async fn receive(outgoing: &OutgoingMessageSender, id: &str) -> anyhow::Result<()> {
    let payload = codex_app_server_transport::take_turn_snapshot(Uuid::parse_str(id)?)?;
    let message: JSONRPCMessage = serde_json::from_slice(&payload)
        .map_err(|_| anyhow::anyhow!("Invalid private question answer"))?;
    anyhow::ensure!(deliver(outgoing, message).await, "Invalid question ID");
    Ok(())
}

pub(super) async fn deliver(outgoing: &OutgoingMessageSender, message: JSONRPCMessage) -> bool {
    if destination(&message).is_none() {
        return false;
    }
    // The source already authenticated the client. Only managed question IDs qualify.
    let client = codex_app_server_transport::ConnectionId(0);
    match message {
        JSONRPCMessage::Response(reply) => {
            outgoing
                .notify_client_response(client, reply.id, reply.result)
                .await
        }
        JSONRPCMessage::Error(error) => {
            outgoing
                .notify_client_error(client, error.id, error.error)
                .await
        }
        _ => return false,
    }
    true
}
