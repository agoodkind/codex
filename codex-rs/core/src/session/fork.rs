//! [ag] Fork additions to `session`.

use super::*;

pub(super) fn apply_instruction_settings(config: &Config, instructions: &mut BaseInstructions) {
    if config.model_catalog.is_none()
        && matches!(
            instructions.provenance,
            Some(BaseInstructionsProvenance::Model { .. })
        )
    {
        if !config.update_plan_enabled {
            instructions.text = codex_prompts::without_update_plan_instructions(&instructions.text);
        }
        if config.request_user_input_blocking_only {
            instructions.text =
                crate::context::blocking_questions::instructions(&instructions.text);
        }
    }
}

impl Session {
    pub(super) fn unified_agent_version(
        &self,
        config: &Config,
        model: Option<MultiAgentVersion>,
    ) -> Option<MultiAgentVersion> {
        let policy = self
            .services
            .thread_extension_data
            .get::<crate::thread_manager::unified_agents::UnifiedAgents>()?;
        Some(policy.for_turn(config, model, self.multi_agent_version()?))
    }

    /// Use the admitted turn's model without changing the original rollout.
    pub(crate) async fn instructions_for_turn(
        &self,
        turn: &TurnContext,
        model: &codex_protocol::openai_models::ModelInfo,
    ) -> BaseInstructions {
        let mut base = self.get_prompt_base_instructions().await;
        if turn.model_client.crossed_provider_boundary()
            && let Some(BaseInstructionsProvenance::Model { model: original }) =
                &mut base.provenance
        {
            original.clone_from(&model.slug);
            base.text = render_model_instructions(model);
            apply_instruction_settings(&turn.config, &mut base);
        }
        base
    }

    // [ag] Keep already running tasks on their original environment.
    pub(crate) fn adopt_launch_environment(
        &self,
        environment: &codex_protocol::launch_environment::EnvironmentSnapshot,
    ) {
        if !environment.is_managed() {
            return;
        }
        if let Some(proxy) = self.services.network_proxy.load_full() {
            proxy.proxy().set_launch_environment(environment);
        }
        if self
            .services
            .mcp_runtime
            .set_launch_environment(environment)
        {
            self.mark_mcp_runtime_dirty(McpRefreshReason::EnvironmentBindingsChanged);
        }
        self.services
            .hooks
            .rcu(|hooks| hooks.with_launch_environment(environment));
    }
}
