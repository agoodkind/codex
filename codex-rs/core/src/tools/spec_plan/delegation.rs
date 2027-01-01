//! [ag] Register only tools the coordinating agent can call directly.

mod search;

use super::*;
use codex_protocol::config_types::ModeKind;
#[cfg(test)]
use codex_protocol::protocol::SessionSource;
use codex_tool_policy::delegation::Coordinator;
use codex_tool_policy::delegation::Extension;

pub(super) fn selection(turn: &TurnContext, store: &ExtensionData) -> Option<Coordinator> {
    Coordinator::select(
        &turn.session_source,
        store.get::<ModeKind>().as_deref().copied(),
    )
}

pub(super) fn unavailable() -> codex_protocol::error::CodexErr {
    CodexErrorDetails::InvalidRequest(
        "Delegation requires subagent tools. Switch to Default or enable subagents.".into(),
    )
    .into()
}

pub(super) fn build(
    coordinator: Coordinator,
    session: &Session,
    store: &ExtensionData,
    mut context: CoreToolPlanContext<'_>,
    mut registry: ToolRegistry,
) -> CodexResult<ToolRouter> {
    let turn = context.turn_context;
    let model = context.model_info;
    if coordinator.mode().pair_key().is_some() && turn.config.subagent_model.is_none() {
        return Err(CodexErrorDetails::InvalidRequest(
            "The saved model pair is unavailable. Select another pair with /model.".into(),
        )
        .into());
    }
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
    let questions = fork::questions(turn);
    if questions.coordinator_picker() {
        registry.add(RequestUserInputHandler {
            wait_for_answer: questions.blocking_only,
            available_modes: vec![coordinator.mode()],
        });
    }
    if coordinator.inspection(tool_environment_mode(context.environments).has_environment()) {
        for handler in crate::tools::handlers::inspection::TOOLS {
            registry.add(handler);
        }
    }

    let environment = tool_environment_mode(context.environments);
    if coordinator.commands() && environment.has_environment() {
        add_shell_tools(&context, &mut registry);
        if model.apply_patch_tool_type.is_some() {
            registry.add(ApplyPatchHandler::new(matches!(
                environment,
                ToolEnvironmentMode::Multiple
            )));
        }
    }
    let suppress = suppress_native_search(turn, turn.apps_enabled());
    let mut standalone = None;
    for executor in extension_tool_executors(session, store) {
        let name = executor.tool_name();
        match coordinator.extension(
            &name,
            turn.multi_agent_version,
            turn.config.multi_agent_v2.tool_namespace.as_deref(),
            || {
                !suppress
                    && standalone_web_search_enabled(turn, model)
                    && turn.config.web_search_mode.value() != WebSearchMode::Disabled
                    && registry.tool_policy.allows(&name)
            },
        ) {
            Extension::Search => {
                registry.add(search::Search(ExtensionToolAdapter::new(executor)));
                standalone = Some(name);
            }
            Extension::Channel => {
                registry.register_external(Arc::new(ExtensionToolAdapter::new(executor)));
            }
            Extension::Hidden => {}
        }
    }
    let mut hosted = Vec::new();
    if coordinator.web() {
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
    let shared_spawn = ToolName::namespaced("provider_agents", "spawn_agent");
    if !(router.exposes_tool(&spawn) || router.exposes_tool(&shared_spawn))
        || !router.can_manage_children()
    {
        return Err(unavailable());
    }
    Ok(router)
}

#[cfg(test)]
mod tests;
