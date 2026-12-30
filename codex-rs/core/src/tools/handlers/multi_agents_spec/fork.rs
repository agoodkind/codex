//! [ag] Keep the advertised account choices consistent with child creation.

use super::*;
use crate::agent::child_config::fork::alternatives;
use crate::config::Config;
use crate::tools::handlers::multi_agents_v2::SpawnAgentHandler;
use crate::tools::multi_agent_tool::multi_agent_v2_handler;
use crate::tools::registry::NativeReview;
use crate::tools::registry::ToolRegistry;
use codex_config::config_toml::SubagentModel;
use codex_config::config_toml::SubagentModelMode;
use codex_tools::ToolExposure;

#[derive(Debug, Clone, Default)]
pub(crate) struct Selection {
    pub(super) choice: Option<SubagentModel>,
    pub(crate) cross_provider: bool,
    pub(crate) shared_task: bool,
    pub(crate) use_shared_by_default: bool,
    prefer_other: bool,
}

impl SpawnAgentToolOptions {
    // OpenAI reserves collaboration.spawn_agent and encrypts its message.
    // Other accounts need a separate, explicitly shared task.
    pub(crate) fn with_provider_tool(
        self,
        selection: &Selection,
        spawn_allowed: bool,
        registry: &mut ToolRegistry,
        exposure: ToolExposure,
        review: NativeReview,
    ) -> Self {
        let forced = selection
            .choice
            .as_ref()
            .is_some_and(|choice| choice.mode == SubagentModelMode::Force);
        let selectable =
            selection.cross_provider && self.expose_spawn_agent_model_overrides && !forced;
        if spawn_allowed && (selection.use_shared_by_default || selectable) {
            let options = Self {
                selection: selection.shared(),
                available_models: Vec::new(),
                ..self.clone()
            };
            let description = "Spawn a subagent with a task shared with the selected provider. Codex shares full history by default. Use fork_turns=none to start without the parent history.";
            let shared = multi_agent_v2_handler(
                SpawnAgentHandler::new(options, Some(description.to_owned())),
                Some("provider_agents"),
                None,
                None,
            );
            registry.register_trusted_with_native_review(shared, exposure, review);
        }
        self
    }
}

impl Selection {
    pub(crate) fn new(config: &Config) -> Self {
        Self {
            choice: config.subagent_model.clone(),
            cross_provider: !alternatives(config).is_empty(),
            shared_task: false,
            use_shared_by_default: config.subagent_model.as_ref().is_some_and(|choice| {
                choice.provider != config.model_provider_id
                    && choice.mode != SubagentModelMode::Prefer
            }) || (config.model_provider.env_key.is_some()
                && config.subagent_model.is_some()),
            prefer_other: config.subagent_model.as_ref().is_some_and(|choice| {
                choice.provider != config.model_provider_id
                    && choice.mode == SubagentModelMode::Prefer
            }),
        }
    }

    pub(crate) fn native(&self) -> Self {
        Self {
            cross_provider: false,
            choice: self.choice.clone().filter(|_| !self.prefer_other),
            ..Default::default()
        }
    }

    pub(crate) fn shared(&self) -> Self {
        Self {
            shared_task: true,
            ..self.clone()
        }
    }

    pub(super) fn apply(
        &self,
        fields: &mut BTreeMap<String, JsonSchema>,
        inherited: Option<&'static str>,
    ) -> Option<String> {
        if self.shared_task {
            fields.insert("task".to_owned(), JsonSchema::string(Some(
                "Plain text assignment to share with the selected account. Include only information intended for that provider.".to_owned()
            )));
        }
        let Some(model) = fields.get_mut("model") else {
            return None;
        };
        if let Some(choice) = &self.choice {
            model.description = Some("Select a model from the subagent catalog.".into());
            if choice.mode == SubagentModelMode::Force {
                fields.remove("model");
                return Some(format!(
                    "Codex always uses provider `{}` and model `{}` for subagents.",
                    choice.provider, choice.model
                ));
            }
        }
        if self.cross_provider {
            fields.insert("model_provider".to_owned(), JsonSchema::string(Some(
                "Provider ID from list_agent_models. Specify it together with model to use another account. That account receives the task and any inherited history.".to_owned()
            )));
        }
        let Some(choice) = &self.choice else {
            return if self.shared_task {
                Some("Choose model_provider and model together from list_agent_models.".to_owned())
            } else {
                inherited.map(str::to_owned)
            };
        };
        let target = if self.cross_provider {
            format!(
                "model_provider=`{}`, model=`{}`",
                choice.provider, choice.model
            )
        } else {
            format!("model=`{}`", choice.model)
        };
        match choice.mode {
            SubagentModelMode::Prefer => Some(format!(
                "Prefer {target} for subagents. Select this target explicitly to use the preference."
            )),
            SubagentModelMode::Default => Some(format!(
                "Omit the model selection to use the subagent default ({target})."
            )),
            SubagentModelMode::Force => unreachable!(),
        }
    }
}
