//! Shared argument parsing and dispatch for native V2 and V3 agent messages.

use super::analytics::ToolCallAnalytics;
use super::*;
use crate::TurnStartOptions;
use crate::agent::api::AgentInput;
use crate::agent::api::AgentTarget;
use crate::agent::api::SendRequest;
use crate::agent::child_config::build_agent_resume_config;
use crate::agent::helper_daybreak::turn::explicit_program_for_agent;
use crate::agent::types::MessageDeliveryMode;
use crate::tools::context::FunctionToolOutput;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Input for the MultiAgentV2 `send_message` tool.
pub(crate) struct SendMessageArgs {
    pub(crate) target: String,
    pub(crate) message: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Input for the MultiAgentV2 `followup_task` tool.
pub(crate) struct FollowupTaskArgs {
    pub(crate) target: String,
    pub(crate) message: String,
}

pub(super) fn message_content(message: String) -> Result<String, FunctionCallError> {
    if message.trim().is_empty() {
        return Err(FunctionCallError::RespondToModel(
            "Empty message can't be sent to an agent".to_string(),
        ));
    }
    Ok(message)
}

/// Handles the shared MultiAgentV2 message flow for both `send_message` and `followup_task`.
pub(super) async fn handle_message_string_tool(
    invocation: ToolInvocation,
    mode: MessageDeliveryMode,
    target: String,
    message: String,
    analytics: &mut ToolCallAnalytics,
) -> Result<FunctionToolOutput, FunctionCallError> {
    let message = agent_message_from_tool(message_content(message)?, &invocation.source);
    handle_agent_message(invocation, mode, target, message, analytics).await
}

pub(super) async fn handle_agent_message(
    invocation: ToolInvocation,
    mode: MessageDeliveryMode,
    target: String,
    message: AgentMessage,
    analytics: &mut ToolCallAnalytics,
) -> Result<FunctionToolOutput, FunctionCallError> {
    let ToolInvocation {
        session,
        step_context,
        call_id,
        ..
    } = invocation;
    let turn = step_context.turn.clone();
    let (owner, receiver_thread_id) = super::side::target(&session, &turn, &target).await?;
    analytics.set_receiver(receiver_thread_id);
    let owner_turn = if owner.thread_id == session.thread_id {
        turn.clone()
    } else {
        owner.new_default_turn().await
    };
    let resume_config =
        build_agent_resume_config(&owner_turn).map_err(FunctionCallError::RespondToModel)?;
    if matches!(message, AgentMessage::Encrypted(_))
        && turn.config.model_provider_id != owner_turn.config.model_provider_id
    {
        return Err(FunctionCallError::RespondToModel(
            "The main chat uses another provider. Use a shared task for that provider.".into(),
        ));
    }
    let display_message = super::fork::display_message(&message); // [ag]
    let receipt = owner
        .services
        .agent_control
        .send(SendRequest {
            caller: owner.thread_id,
            target: AgentTarget::Id(receiver_thread_id),
            resume_config,
            input: AgentInput::Message {
                message,
                mode,
                source_response_id: step_context.source_response_id.get().cloned(),
                source_tool_call_id: session
                    .services
                    .rollout_thread_trace
                    .is_enabled()
                    .then(|| call_id.clone()),
            },
            start_options: TurnStartOptions {
                parent_turn_id: (mode != MessageDeliveryMode::QueueOnly)
                    .then(|| turn.sub_id.clone()),
                root_turn_id: turn.turn_metadata_state.root_turn_id(),
                turn_trigger: turn.turn_metadata_state.current_turn_trigger(),
                cyber_access_program: explicit_program_for_agent(&owner_turn),
                ..Default::default()
            },
        })
        .await
        .map_err(|err| collab_v2_agent_error(receiver_thread_id, err))?;
    let receiver_agent_path = receipt.metadata.agent_path.ok_or_else(|| {
        FunctionCallError::RespondToModel("target agent is missing an agent_path".to_string())
    })?;
    emit_sub_agent_activity(
        &session,
        &turn,
        SubAgentActivityItem {
            message: display_message,
            model: None,
            reasoning_effort: None,
            id: call_id.into(),
            agent_thread_id: receiver_thread_id,
            agent_path: receiver_agent_path,
            kind: SubAgentActivityKind::Interacted,
        },
    )
    .await;

    let response = super::side::delivery(&session, &owner, receiver_thread_id);
    Ok(FunctionToolOutput::from_text(response, Some(true)))
}
