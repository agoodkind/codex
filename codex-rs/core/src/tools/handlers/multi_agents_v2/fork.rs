//! [ag] Submit new plain text assignments to existing workers on another account.

use super::analytics::ToolCallAnalytics;
use super::message_tool::handle_agent_message;
use super::message_tool::message_content;
use super::*;
use crate::agent::types::MessageDeliveryMode;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolSpec;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedTask {
    target: String,
    task: String,
}

pub(super) fn display_message(
    message: &AgentMessage,
) -> Option<codex_protocol::items::SubAgentActivityMessage> {
    match message {
        AgentMessage::Plaintext(text) => Some(
            codex_protocol::items::SubAgentActivityMessage::Sent(text.clone()),
        ),
        AgentMessage::Encrypted(_) => None,
    }
}

pub(crate) struct Followup;

impl ToolExecutor<ToolInvocation> for Followup {
    fn tool_name(&self) -> ToolName {
        ToolName::plain("followup_task")
    }

    fn spec(&self) -> ToolSpec {
        let properties = BTreeMap::from([
            (
                "target".to_string(),
                JsonSchema::string(Some("Existing worker path.".into())),
            ),
            (
                "task".to_string(),
                JsonSchema::string(Some(
                    "Plain text assignment intended for the worker's provider.".into(),
                )),
            ),
        ]);
        ToolSpec::Function(ResponsesApiTool {
            name: self.tool_name().name,
            description: "Start another turn on a worker created with provider_agents.spawn_agent. Share the assignment with its provider.".into(),
            strict: false,
            defer_loading: None,
            parameters: JsonSchema::object(properties, Some(vec!["target".into(), "task".into()]), Some(false.into())),
            output_schema: None,
        })
    }

    fn handle(&self, invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(async move {
            let args: SharedTask =
                parse_arguments(&function_arguments(invocation.payload.clone())?)?;
            let mut analytics = ToolCallAnalytics::new(&invocation, CollabAgentTool::FollowupTask);
            let result = handle_agent_message(
                invocation,
                MessageDeliveryMode::TriggerTurn,
                args.target,
                AgentMessage::Plaintext(message_content(args.task)?),
                &mut analytics,
            )
            .await
            .map(boxed_tool_output);
            analytics.finish(&result);
            result
        })
    }
}

impl CoreToolRuntime for Followup {
    fn matches_kind(&self, payload: &ToolPayload) -> bool {
        matches!(payload, ToolPayload::Function { .. })
    }
}
