//! [ag] Let the agent enter Plan mode. Only the operator can leave it.

use crate::function_tool::FunctionCallError;
use crate::function_tool::FunctionCallError::RespondToModel;
use crate::session::turn_context::TurnContext;
use crate::tools::context::FunctionToolOutput;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolOutput;
use crate::tools::context::ToolPayload;
use crate::tools::context::boxed_tool_output;
use crate::tools::handlers::parse_arguments;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use codex_features::Feature;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::SessionSource;
use codex_protocol::request_user_input::RequestUserInputArgs;
use codex_protocol::request_user_input::RequestUserInputQuestion;
use codex_protocol::request_user_input::RequestUserInputQuestionOption;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use serde::Deserialize;
use std::collections::BTreeMap;

const NAME: &str = "enter_plan_mode";
const QUESTION_ID: &str = "plan_reentry";
const ENTER: &str = "Enter Plan mode";
const STAY: &str = "Stay in Default";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnterPlanModeArgs {}

pub(crate) struct EnterPlanModeHandler;

impl ToolExecutor<ToolInvocation> for EnterPlanModeHandler {
    fn tool_name(&self) -> ToolName {
        ToolName::plain(NAME)
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::Function(ResponsesApiTool {
            name: NAME.to_string(),
            description: "Enter Plan mode when the user requests planning or substantial design decisions need agreement before implementation. Use enter_plan_mode alone. Follow the new mode instructions on the next request. Only the user can leave Plan mode.".to_string(),
            strict: false,
            defer_loading: None,
            parameters: JsonSchema::object(BTreeMap::new(), None, Some(false.into())),
            output_schema: None,
        })
    }

    fn handle(&self, invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(Self::enter(invocation))
    }
}

impl CoreToolRuntime for EnterPlanModeHandler {
    fn is_builtin_control_tool(&self) -> bool {
        true
    }
}

impl EnterPlanModeHandler {
    pub(crate) fn available(turn: &TurnContext) -> bool {
        // The app server samples the parent's prompt and intercepts every response before tool execution.
        let sample = matches!(&turn.session_source, SessionSource::Custom(source) if source == "thread_sample");
        !turn.root_capabilities_restricted
            && (sample
                || matches!(
                    turn.session_source,
                    SessionSource::Cli | SessionSource::VSCode
                ))
            && turn.supports_elicitation()
            && turn.config.include_collaboration_mode_instructions
    }

    async fn enter(invocation: ToolInvocation) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
        let ToolInvocation {
            session,
            step_context,
            payload,
            call_id,
            ..
        } = invocation;
        let turn = &step_context.turn;
        if !Self::available(turn) || matches!(turn.session_source, SessionSource::Custom(_)) {
            return Err(RespondToModel(
                "Plan mode requires an interactive root chat with mode instructions enabled."
                    .to_string(),
            ));
        }
        let ToolPayload::Function { arguments } = payload else {
            return Err(RespondToModel(
                "Expected enter_plan_mode function arguments.".to_string(),
            ));
        };
        let _: EnterPlanModeArgs = parse_arguments(&arguments)?;
        if step_context.mode() == ModeKind::Plan {
            return Err(RespondToModel("Plan mode is already active.".to_string()));
        }
        if session
            .plan_reentry_requires_confirmation(&turn.sub_id)
            .await
        {
            let verify = turn.config.features.enabled(Feature::GuardianApproval);
            let response = session
                .prompt_user(turn, call_id.into(), reentry_prompt(), verify)
                .await;
            let choice = response
                .as_ref()
                .and_then(|reply| reply.answers.get(QUESTION_ID))
                .and_then(|answer| answer.answers.first());
            if choice.is_none_or(|label| label != ENTER) {
                return Err(RespondToModel(
                    "The user did not approve reentering Plan mode. Continue in Default mode."
                        .to_string(),
                ));
            }
        }
        session
            .switch_collaboration_mode(&turn.sub_id, ModeKind::Plan, Some(&step_context))
            .await
            .map_err(|error| RespondToModel(error.to_string()))?;
        Ok(boxed_tool_output(FunctionToolOutput::from_text(
            "Entered Plan mode. Follow the Plan mode instructions.".to_string(),
            Some(true),
        )))
    }
}

fn reentry_prompt() -> RequestUserInputArgs {
    RequestUserInputArgs {
        is_blocking: true,
        auto_resolution_ms: None,
        questions: vec![RequestUserInputQuestion {
            id: QUESTION_ID.to_string(),
            header: "Plan mode".to_string(),
            question: "The agent wants to return to Plan mode during this turn. Allow the switch?"
                .to_string(),
            is_other: false,
            is_secret: false,
            options: Some(vec![
                RequestUserInputQuestionOption {
                    label: ENTER.to_string(),
                    description: "Pause implementation and continue planning.".to_string(),
                },
                RequestUserInputQuestionOption {
                    label: STAY.to_string(),
                    description: "Continue the current task in Default mode.".to_string(),
                },
            ]),
        }],
    }
}

#[cfg(test)]
#[path = "enter_plan_mode_tests.rs"]
mod tests;
