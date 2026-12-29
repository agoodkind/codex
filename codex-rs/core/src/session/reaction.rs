//! [ag] The terminal opts into reactions for each submitted message.

use super::TurnInput;
use super::session::Session;
use super::step_context::StepContext;
use super::turn_context::TurnContext;
use crate::function_tool::FunctionCallError;
use crate::tools::context::FunctionToolOutput;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolPayload;
use crate::tools::context::boxed_tool_output;
use crate::tools::handlers::parse_arguments;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use codex_history::ResponseItemEnvelope;
use codex_protocol::items::FunctionCallOutputItem;
use codex_protocol::items::FunctionCallOutputKind;
use codex_protocol::items::TurnItem;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::models::ResponseItem;
use codex_protocol::reaction::ITEM_PREFIX;
use codex_protocol::reaction::METADATA_KEY;
use codex_protocol::reaction::NAMESPACE;
use codex_protocol::reaction::Reaction;
use codex_protocol::reaction::TOOL_NAME;
use codex_protocol::turn_input::ResponsesApiClientMetadataUpdate;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiNamespace;
use codex_tools::ResponsesApiNamespaceTool;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;

pub(super) fn take_preference(metadata: &mut ResponsesApiClientMetadataUpdate) -> bool {
    fn take(map: &mut Option<HashMap<String, String>>) -> Option<String> {
        let values = map.as_mut()?;
        let value = values.remove(METADATA_KEY)?;
        if values.is_empty() {
            *map = None;
        }
        Some(value)
    }
    let replacement = take(&mut metadata.replacement);
    take(&mut metadata.patch).or(replacement).as_deref() == Some("true")
}

struct Target {
    client_id: String,
    recorded: OnceLock<()>,
}

// The first step builds its tools before prompt hooks decide which inputs to record.
pub(super) fn select_target<'a>(
    turn: &TurnContext,
    mut inputs: impl DoubleEndedIterator<Item = &'a TurnInput>,
) {
    let Some(TurnInput::UserInput {
        client_id,
        metadata,
        ..
    }) = inputs.rfind(|input| matches!(input, TurnInput::UserInput { .. }))
    else {
        return;
    };
    turn.extension_data.remove::<Target>();
    if metadata.agent_reactions
        && metadata.origin.is_user()
        && let Some(id) = client_id.as_ref().filter(|id| !id.is_empty())
    {
        turn.extension_data.insert(Target {
            client_id: id.clone(),
            recorded: OnceLock::new(),
        });
    }
}

pub(super) fn confirm_target(turn: &TurnContext, client_id: Option<&str>) {
    if let Some(target) = turn.extension_data.get::<Target>()
        && client_id == Some(target.client_id.as_str())
    {
        target.recorded.get_or_init(|| ());
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    emoji: String,
}

pub(crate) struct Handler(Arc<Target>);

impl Handler {
    pub(crate) fn for_turn(turn: &TurnContext) -> Option<Self> {
        if turn.root_capabilities_restricted {
            return None;
        }
        turn.extension_data.get::<Target>().map(Self)
    }
}

impl ToolExecutor<ToolInvocation> for Handler {
    fn tool_name(&self) -> ToolName {
        ToolName::namespaced(NAMESPACE, TOOL_NAME)
    }

    fn spec(&self) -> ToolSpec {
        let tool = ResponsesApiTool {
            name: TOOL_NAME.into(),
            description: "React to the latest user message with one emoji when it fully answers the message. A reaction ends the turn. Use react_to_message alone without other calls or text.".into(),
            strict: false,
            defer_loading: None,
            parameters: JsonSchema::object(
                BTreeMap::from([("emoji".into(), JsonSchema::string(Some("Supply one Unicode emoji.".into())))]),
                Some(vec!["emoji".into()]),
                Some(false.into()),
            ),
            output_schema: None,
        };
        ToolSpec::Namespace(ResponsesApiNamespace {
            name: NAMESPACE.into(),
            description: "Ask the user questions.".into(),
            tools: vec![ResponsesApiNamespaceTool::Function(tool)],
        })
    }

    fn handle(&self, invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(async move {
            let ToolPayload::Function { arguments } = invocation.payload else {
                return Err(FunctionCallError::RespondToModel(
                    "Supply an emoji argument.".into(),
                ));
            };
            let Arguments { emoji } = parse_arguments(&arguments)?;
            let emoji = emojis::get(&emoji).ok_or_else(|| {
                FunctionCallError::RespondToModel("Supply exactly one Unicode emoji.".into())
            })?;
            if self.0.recorded.get().is_none() {
                return Err(FunctionCallError::RespondToModel(
                    "The message is unavailable.".into(),
                ));
            }
            invocation.step_context.extension_data.insert(Request {
                id: invocation.call_id.to_string(),
                target: Arc::clone(&self.0),
                emoji: emoji.as_str(),
            });
            Ok(boxed_tool_output(FunctionToolOutput::from_text(
                format!(
                    "The agent requested a {} reaction. Only a standalone reaction can end the turn.",
                    emoji.as_str()
                ),
                Some(true),
            )))
        })
    }
}

impl CoreToolRuntime for Handler {
    fn is_builtin_control_tool(&self) -> bool {
        true
    }
}

struct Request {
    id: String,
    target: Arc<Target>,
    emoji: &'static str,
}

/// Wait for the full response and a successful tool result before publishing a reaction.
#[derive(Default)]
pub(super) struct Response {
    outputs: usize,
    successful_call: Option<String>,
}

impl Response {
    pub(super) fn observe(&mut self, item: &ResponseItem) {
        if !matches!(item, ResponseItem::Reasoning { .. }) {
            self.outputs += 1;
        }
    }

    pub(super) fn observe_result(&mut self, result: Option<&ResponseItemEnvelope>) {
        if self.outputs == 1
            && let Some(ResponseItem::FunctionCallOutput {
                call_id, output, ..
            }) = result.map(|result| &result.item)
            && output.success == Some(true)
        {
            self.successful_call.clone_from(call_id);
        }
    }

    pub(super) async fn publish(self, session: &Session, step: &StepContext) -> bool {
        let Some(request) = step.extension_data.remove::<Request>() else {
            return false;
        };
        if self.successful_call.as_ref() != Some(&request.id) {
            return false;
        }
        let turn = &step.turn;
        // Steer admission takes this lock. A pending prompt invalidates the model's selection.
        {
            let active = session.active_turn.lock().await;
            let Some(running) = active.as_ref().and_then(|active| active.running_for(turn)) else {
                return false;
            };
            if running.pending_input.has_user_input()
                || !turn
                    .extension_data
                    .get::<Target>()
                    .is_some_and(|target| Arc::ptr_eq(&target, &request.target))
            {
                return false;
            }
            turn.extension_data.remove::<Target>();
        }
        let reaction = Reaction {
            client_id: request.target.client_id.clone(),
            emoji: request.emoji.into(),
        };
        let item = TurnItem::FunctionCallOutput(FunctionCallOutputItem {
            id: format!("{ITEM_PREFIX}{}", request.id),
            namespace: Some(NAMESPACE.into()),
            name: TOOL_NAME.into(),
            kind: Some(FunctionCallOutputKind::ToolResult),
            is_steer: false,
            output: FunctionCallOutputBody::Text(
                serde_json::to_string(&reaction).expect("serialize reaction strings"),
            ),
        });
        session.emit_turn_item_completed(turn, item).await;
        true
    }
}
