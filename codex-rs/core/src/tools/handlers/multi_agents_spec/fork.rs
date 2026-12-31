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
use codex_tool_policy::spawn::Preference;
use codex_tool_policy::spawn::Providers;
use codex_tools::ToolExposure;

#[derive(Debug, Clone, Default)]
pub(crate) struct Selection {
    pub(super) choice: Option<SubagentModel>,
    pub(crate) providers: Providers,
    pub(crate) shared_task: bool,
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
        if selection
            .providers
            .shared_spawn(spawn_allowed, self.expose_spawn_agent_model_overrides)
        {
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
        let choice = config.subagent_model.as_ref().map(|choice| {
            let preference = match choice.mode {
                SubagentModelMode::Prefer => Preference::Prefer,
                SubagentModelMode::Default => Preference::Default,
                SubagentModelMode::Force => Preference::Force,
            };
            (choice.provider.as_str(), preference)
        });
        Self {
            choice: config.subagent_model.clone(),
            providers: Providers::select(
                &config.model_provider_id,
                config.model_provider.env_key.is_some(),
                !alternatives(config).is_empty(),
                choice,
            ),
            shared_task: false,
        }
    }

    pub(crate) fn native(&self) -> Self {
        Self {
            choice: self.choice.clone().filter(|_| !self.providers.prefer_other),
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
        if self.providers.cross_provider {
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
        let target = if self.providers.cross_provider {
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
