//! [ag] Apply tool visibility decisions to the active registry.

use super::*;
use codex_tool_policy::Picker;
use codex_tool_policy::Questions;
use codex_tool_policy::spawn::Providers;

#[cfg(test)]
mod tests;

// A user-configured server can replace the daemon under the same name.
pub(super) fn prefer_direct_chat_read(
    source: &codex_mcp::McpServerSource,
    server: &str,
    tool: &str,
    strict: bool,
    omitted: ToolExposures,
) -> bool {
    !strict
        && !omitted.contains(ToolExposures::DIRECT)
        && server == "codex_threads"
        && matches!(tool, "read_thread" | "list_threads")
        && matches!(source, codex_mcp::McpServerSource::Extension { id, .. } if id == "daemon_threads_mcp")
}

pub(super) fn questions(turn: &TurnContext) -> Questions {
    Questions {
        enabled: turn.config.experimental_request_user_input_enabled,
        blocking_only: turn.config.request_user_input_blocking_only,
        restricted: turn.root_capabilities_restricted,
    }
}

pub(super) fn add_picker(
    context: &CoreToolPlanContext<'_>,
    registry: &mut ToolRegistry,
    questions: Questions,
) {
    let Some(picker) = questions.picker() else {
        return;
    };
    let handler = RequestUserInputHandler {
        wait_for_answer: questions.blocking_only,
        available_modes: request_user_input_available_modes(
            context.turn_context.config.features.get(),
        ),
    };
    let exposure = match picker {
        Picker::DirectModelOnly => ToolExposure::DirectModelOnly,
        Picker::Discoverable => context.exposure_when_discoverable(registry, &handler.tool_name()),
    };
    registry.add_with_exposure(handler, exposure);
}

pub(super) fn add_provider_followup(
    context: &CoreToolPlanContext<'_>,
    registry: &mut ToolRegistry,
    providers: Providers,
    namespace: Option<&str>,
    exposure: ToolExposure,
    native_review: NativeReview,
) {
    if providers.cross_provider
        && context.tool_policy.allows(&ToolName::new(
            namespace.map(str::to_owned),
            "followup_task",
        ))
    {
        registry.register_trusted_with_native_review(
            multi_agent_v2_handler(
                crate::tools::handlers::multi_agents_v2::fork::Followup,
                Some("provider_agents"),
                None,
                None,
            ),
            exposure,
            native_review,
        );
    }
}
