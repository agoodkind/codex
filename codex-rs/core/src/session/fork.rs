//! [ag] Fork additions to `session`.

use super::*;

pub(super) fn apply_instruction_settings(config: &Config, instructions: &mut BaseInstructions) {
    if config.model_catalog.is_none()
        && matches!(
            instructions.provenance,
            Some(BaseInstructionsProvenance::Model { .. })
        )
    {
        codex_prompts::question_guidance::apply(
            &mut instructions.text,
            config.update_plan_enabled,
            config.request_user_input_blocking_only,
        );
    }
}

impl Session {
    pub(super) async fn show_received_message(
        &self,
        turn: &TurnContext,
        mail: &crate::PendingAgentMessage,
    ) {
        use crate::agent_communication::AgentCommunicationKind;
        use codex_protocol::items::SubAgentActivityItem;
        use codex_protocol::items::SubAgentActivityMessage;
        use codex_protocol::protocol::SubAgentActivityKind;

        let Some(delivery) = &mail.delivery else {
            return;
        };
        if mail.encrypted_content.is_some()
            || !matches!(
                mail.kind(),
                Some(
                    AgentCommunicationKind::Message
                        | AgentCommunicationKind::ParentMessage
                        | AgentCommunicationKind::Followup
                        | AgentCommunicationKind::Spawn
                )
            )
        {
            return;
        }
        let text = mail
            .content
            .split_once("\nPayload:\n")
            .map_or(mail.content.as_str(), |(_, body)| body);
        if text.trim().is_empty() {
            return;
        }
        let activity = SubAgentActivityItem {
            message: Some(SubAgentActivityMessage::Received(text.to_owned())),
            model: None,
            reasoning_effort: None,
            id: format!(
                "received-{}",
                mail.id.as_ref().map_or_else(
                    || uuid::Uuid::now_v7().to_string(),
                    |id| id.as_str().to_owned()
                )
            ),
            kind: SubAgentActivityKind::Interacted,
            agent_thread_id: delivery.sender,
            agent_path: mail.author.clone(),
        };
        crate::tools::handlers::multi_agents_v2::emit_sub_agent_activity(self, turn, activity)
            .await;
    }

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
