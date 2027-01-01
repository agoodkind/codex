//! [ag] Assemble the provider request from the captured step.

use crate::client_common::Prompt;
use crate::session::step_context::StepContext;
use codex_protocol::models::BaseInstructions;
use codex_protocol::models::ResponseItem;
use codex_tools::ToolSpec;
use tracing::instrument;

#[instrument(level = "trace", skip_all)]
pub(crate) fn build_prompt(
    input: Vec<ResponseItem>,
    step_context: &StepContext,
    top_level_instructions: Option<BaseInstructions>,
) -> Prompt {
    let turn_context = &step_context.turn;
    let output_schema = codex_provider_request::OutputSchema::for_request(
        turn_context.final_output_json_schema.as_ref(),
        crate::guardian::is_basic_session_source(&turn_context.session_source),
    );
    Prompt {
        input,
        tools: codex_provider_request::visible_tools(
            step_context.tool_router.model_visible_specs(),
            top_level_instructions.is_some(),
            |tool| matches!(tool, ToolSpec::WebSearch { .. }),
        ),
        parallel_tool_calls: true,
        base_instructions: top_level_instructions.unwrap_or_else(|| BaseInstructions {
            text: String::new(),
            provenance: None,
        }),
        output_schema: output_schema.schema,
        output_schema_strict: output_schema.strict,
        prompt_cache_ttl: turn_context.prompt_cache_ttl,
        cyber_access_program: turn_context.cyber_access_program,
        saved_program: turn_context.extension_data.get(),
        retry_route: turn_context.extension_data.get(),
    }
}
