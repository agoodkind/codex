//! [ag] Resolve explicitly scoped worker operations through the owning chat.

use super::*;
use crate::session::session::Session;
use crate::session::step_context::StepContext;
use crate::session::turn_context::TurnContext;
use codex_protocol::ThreadId;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::ThreadSource;
use std::sync::Arc;

const PREFIX: &str = "main:";

pub(super) fn delivery(caller: &Session, owner: &Session, worker: ThreadId) -> String {
    if caller.thread_id == owner.thread_id {
        return String::new();
    }
    format!(
        "The main chat worker accepted the message. Verify its reply with read_thread using {worker} as threadId. Use wait_threads if needed. The side chat's wait_agent cannot observe this worker."
    )
}

fn reject(message: &str) -> FunctionCallError {
    FunctionCallError::RespondToModel(message.to_owned())
}

async fn main_chat(side: &Session, write: bool) -> Result<Arc<Session>, FunctionCallError> {
    let caller = side.thread_config_snapshot().await;
    let parent = caller
        .forked_from_thread_id
        .filter(|_| {
            caller.thread_source.as_ref().map(ThreadSource::as_str)
                == Some(ThreadSource::TUI_SIDE_CHAT)
                && !caller.session_source.is_non_root_agent()
        })
        .ok_or_else(|| reject("Only a side chat can select main chat workers."))?;
    let manager = side
        .services
        .local_agent_runtime
        .upgrade()
        .map_err(collab_spawn_error)?;
    let thread = manager
        .get_thread(parent)
        .await
        .map_err(|_| reject("Reopen the main chat to manage its workers."))?;
    let owner = thread.config_snapshot().await;
    if side.multi_agent_version() != Some(MultiAgentVersion::V2)
        || owner.session_source.is_non_root_agent()
        || thread.multi_agent_version() != Some(MultiAgentVersion::V2)
        || owner.thread_source.as_ref().map(ThreadSource::as_str)
            == Some(ThreadSource::TUI_SIDE_CHAT)
    {
        return Err(reject(
            "This parent does not support main chat worker controls.",
        ));
    }
    if write
        && (caller.permission_profile != owner.permission_profile
            || caller.approval_policy != owner.approval_policy
            || caller.approvals_reviewer != owner.approvals_reviewer
            || caller.workspace_roots != owner.workspace_roots)
    {
        return Err(reject(
            "The chat permissions differ. Manage this worker in the main chat.",
        ));
    }
    Ok(Arc::clone(&thread.session))
}

pub(super) async fn list(
    side: &Session,
    prefix: &str,
) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
    let owner = main_chat(side, false).await?;
    let source = owner.thread_config_snapshot().await.session_source;
    let agents = owner
        .services
        .agent_control
        .list(
            owner.thread_id,
            None,
            &source,
            (!prefix.is_empty()).then_some(prefix),
        )
        .await
        .map_err(collab_spawn_error)?;
    let workers = agents
        .into_iter()
        .filter(|agent| agent.thread_id != owner.thread_id)
        .map(|agent| {
            serde_json::json!({
                "target": format!("{PREFIX}{}",agent.thread_id),
                "threadId":agent.thread_id,
                "path":agent.metadata.agent_path,
                "nickname":agent.metadata.agent_nickname,
                "status":agent.status,
            })
        })
        .collect::<Vec<_>>();
    Ok(agent_tool_output(
        "list_agents",
        serde_json::json!({"mainThreadId":owner.thread_id,"agents":workers}),
    ))
}

pub(super) async fn target(
    session: &Arc<Session>,
    turn: &Arc<TurnContext>,
    target: &str,
) -> Result<(Arc<Session>, ThreadId), FunctionCallError> {
    let Some(id) = target.strip_prefix(PREFIX) else {
        return match resolve_agent_target(session, turn, target).await {
            Ok(id) => Ok((Arc::clone(session), id)),
            Err(error) => {
                let config = session.thread_config_snapshot().await;
                if config.thread_source.as_ref().map(ThreadSource::as_str)
                    == Some(ThreadSource::TUI_SIDE_CHAT)
                {
                    return Err(reject(
                        "Local worker not found. For a requested main chat action, call list_agents with path_prefix main: and use the returned target. Use followup_task to request work or a reply.",
                    ));
                }
                Err(error)
            }
        };
    };
    let owner = main_chat(session, true).await?;
    let id = ThreadId::from_string(id)
        .map_err(|_| reject("Use the target from list_agents with path_prefix main:."))?;
    if owner.thread_id == id {
        return Err(reject(
            "Select a worker. Use send_message_to_thread for the main chat.",
        ));
    }
    // The owner's controller checks membership again on send and interrupt.
    Ok((owner, id))
}

pub(super) async fn spawn_context(
    session: &Arc<Session>,
    step: &Arc<StepContext>,
    name: &mut String,
    message: &AgentMessage,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Result<(Arc<Session>, Arc<StepContext>), FunctionCallError> {
    let Some(task) = name.strip_prefix(PREFIX) else {
        return Ok((Arc::clone(session), Arc::clone(step)));
    };
    let owner = main_chat(session, true).await?;
    let turn = owner.new_default_turn().await;
    if matches!(message, AgentMessage::Encrypted(_))
        && turn.config.model_provider_id != step.turn.config.model_provider_id
    {
        return Err(reject(
            "The main chat uses another provider. Use a shared task for that provider.",
        ));
    }
    let parent_step = Box::pin(owner.capture_step_context(turn, cancellation))
        .await
        .map_err(collab_spawn_error)?;
    *name = task.to_string();
    Ok((owner, parent_step))
}
