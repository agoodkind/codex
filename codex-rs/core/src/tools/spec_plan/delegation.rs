//! [ag] Register only tools the coordinating agent can call directly.

mod search;

use super::*;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::SessionSource;

pub(super) fn selection(turn: &TurnContext, store: &ExtensionData) -> Option<ModeKind> {
    if matches!(
        turn.session_source,
        SessionSource::SubAgent(_) | SessionSource::Internal(_)
    ) {
        return None;
    }
    store
        .get::<ModeKind>()
        .map(|mode| *mode)
        .filter(|mode| mode.is_delegation())
}

pub(super) fn unavailable() -> codex_protocol::error::CodexErr {
    CodexErrorDetails::InvalidRequest(
        "Delegation requires subagent tools. Switch to Default or enable subagents.".into(),
    )
    .into()
}

pub(super) fn build(
    mode: ModeKind,
    session: &Session,
    store: &ExtensionData,
    mut context: CoreToolPlanContext<'_>,
    mut registry: ToolRegistry,
) -> CodexResult<ToolRouter> {
    let turn = context.turn_context;
    let model = context.model_info;
    if violates_sandbox_requirement(&context) {
        return Err(CodexErrorDetails::InvalidRequest(
            "Delegation requires a managed sandbox in every selected environment.".into(),
        )
        .into());
    }
    if !collab_tools_enabled(turn, model) {
        return Err(unavailable());
    }
    context.can_defer_tools = false;
    add_collaboration_tools(&context, &mut registry);
    if turn.config.update_plan_enabled {
        registry.add(PlanHandler);
    }
    if turn.config.experimental_request_user_input_enabled && !turn.root_capabilities_restricted {
        registry.add(RequestUserInputHandler {
            wait_for_answer: turn.config.request_user_input_blocking_only,
            available_modes: vec![mode],
        });
    }
    if mode != ModeKind::Delegation && tool_environment_mode(context.environments).has_environment()
    {
        for handler in crate::tools::handlers::inspection::TOOLS {
            registry.add(handler);
        }
    }

    let web = mode == ModeKind::DelegationWeb;
    let suppress = suppress_native_search(turn, turn.apps_enabled());
    let mut standalone = None;
    for executor in extension_tool_executors(session, store) {
        let name = executor.tool_name();
        if web
            && !suppress
            && standalone_web_search_enabled(turn, model)
            && turn.config.web_search_mode.value() != WebSearchMode::Disabled
            && name == ToolName::namespaced("web", "run")
            && registry.tool_policy.allows(&name)
        {
            registry.add(search::Search(ExtensionToolAdapter::new(executor)));
            standalone = Some(name);
        } else if turn.multi_agent_version == MultiAgentVersion::V3
            && name.namespace == turn.config.multi_agent_v2.tool_namespace
            && matches!(name.name.as_str(), "post" | "subscribe" | "unsubscribe")
        {
            registry.register_external(Arc::new(ExtensionToolAdapter::new(executor)));
        }
    }
    let mut hosted = Vec::new();
    if web {
        hosted = hosted_model_tool_specs(turn, model, suppress, standalone.as_slice());
        hosted.retain(|spec| registry.tool_policy.allows(&ToolName::plain(spec.name())));
    }
    // Code Mode normally hides direct tools. Coordinators never receive its executor.
    for tool in registry.entries_mut() {
        tool.exposure = ToolExposure::DirectModelOnly;
    }
    let spawn = if multi_agent_v2_enabled(turn) {
        ToolName::new(
            turn.config.multi_agent_v2.tool_namespace.clone(),
            "spawn_agent",
        )
    } else {
        ToolName::namespaced(MULTI_AGENT_V1_NAMESPACE, "spawn_agent")
    };
    let router = assemble_tool_router(
        turn,
        model,
        registry,
        hosted,
        ToolMode::Direct,
        BTreeMap::new(),
        None,
    )?;
    if !router.exposes_tool(&spawn) || !router.can_manage_children() {
        return Err(unavailable());
    }
    Ok(router)
}

#[cfg(test)]
mod tests;
