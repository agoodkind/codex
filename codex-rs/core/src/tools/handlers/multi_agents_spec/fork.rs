//! [ag] Keep the advertised account choices consistent with child creation.

use super::*;
use crate::agent::child_config::fork::SpawnRoute;
use crate::agent::child_config::fork::alternatives;
use crate::agent::child_config::fork::team_members;
use crate::config::Config;
use crate::tools::handlers::multi_agents_v2::SpawnAgentHandler;
use crate::tools::multi_agent_tool::multi_agent_v2_handler;
use crate::tools::registry::NativeReview;
use crate::tools::registry::ToolRegistry;
use codex_config::config_toml::SubagentModel;
use codex_config::config_toml::SubagentModelMode;
use codex_config::config_toml::delegation::Member;
use codex_tool_policy::spawn::Preference;
use codex_tool_policy::spawn::Providers;
use codex_tools::ToolExposure;

#[derive(Debug, Clone, Default)]
pub(crate) struct Selection {
    pub(super) choice: Option<SubagentModel>,
    pub(crate) providers: Providers,
    pub(crate) shared_task: bool,
    members: Option<Vec<Member>>,
    shared_members: Vec<Member>,
    native_roster: Vec<Member>,
}

impl ToolRegistry {
    pub(crate) fn add_v1_spawn(
        &mut self,
        enabled: bool,
        handler: crate::tools::handlers::multi_agents::SpawnAgentHandler,
        exposure: ToolExposure,
    ) {
        if enabled {
            self.add_with_exposure(handler, exposure);
        }
    }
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
        if selection.shared_spawn(spawn_allowed, self.expose_spawn_agent_model_overrides) {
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
    pub(crate) fn new(config: &Config, v2: bool) -> Self {
        if config.active_team.is_some() {
            let route = if v2 {
                SpawnRoute::Native
            } else {
                SpawnRoute::Plaintext
            };
            return Self {
                members: Some(team_members(config, route).cloned().collect()),
                shared_members: if v2 {
                    team_members(config, SpawnRoute::Shared).cloned().collect()
                } else {
                    Vec::new()
                },
                providers: Providers::select(
                    &config.model_provider_id,
                    config.model_provider.env_key.is_some(),
                    !alternatives(config).is_empty(),
                    None,
                ),
                ..Default::default()
            };
        }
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
            ..Default::default()
        }
    }

    pub(crate) fn lookup_enabled(&self, catalog_enabled: bool) -> bool {
        self.members.is_none() && self.providers.lookup(catalog_enabled)
    }

    pub(crate) fn native_spawn(&self) -> bool {
        self.members
            .as_ref()
            .map_or(!self.providers.shared_by_default, |members| {
                !members.is_empty()
            })
    }

    pub(crate) fn v1_spawn(&self) -> bool {
        self.members
            .as_ref()
            .is_none_or(|members| !members.is_empty())
    }

    fn shared_spawn(&self, spawn_allowed: bool, overrides: bool) -> bool {
        if self.members.is_some() {
            return spawn_allowed && !self.shared_members.is_empty();
        }
        self.providers.shared_spawn(spawn_allowed, overrides)
    }

    pub(super) fn generic_model_guidance(&self) -> bool {
        self.members.is_none() && self.native_roster.is_empty() && self.choice.is_none()
    }

    pub(super) fn requires_member(&self) -> bool {
        self.members
            .as_ref()
            .is_some_and(|members| members.len() > 1)
    }

    pub(crate) fn native(&self) -> Self {
        Self {
            choice: self.choice.clone().filter(|_| !self.providers.prefer_other),
            // The native V2 tool has a fixed schema. Keep the roster in its description.
            native_roster: self.members.clone().unwrap_or_default(),
            ..Default::default()
        }
    }

    pub(crate) fn shared(&self) -> Self {
        Self {
            shared_task: true,
            members: self.members.as_ref().map(|_| self.shared_members.clone()),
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
        if !self.native_roster.is_empty() {
            let mut description = if self.native_roster.len() == 1 {
                "Omit model and reasoning_effort to use this team's only local subagent.".to_owned()
            } else {
                "Choose a listed team model. Specify reasoning_effort if the model has multiple effort levels.".to_owned()
            };
            describe_members(&mut description, &self.native_roster);
            return Some(description);
        }
        if let Some(members) = &self.members {
            fields.remove("model");
            fields.remove("model_provider");
            fields.remove("reasoning_effort");
            let mut description = if self.requires_member() {
                "Choose an Agent Team member for this task.".to_owned()
            } else {
                "This tool uses its sole eligible Agent Team member when team_member is omitted."
                    .to_owned()
            };
            describe_members(&mut description, members);
            fields.insert(
                "team_member".to_owned(),
                JsonSchema::string_enum(
                    members.iter().map(|member| json!(member.id)).collect(),
                    Some(description),
                ),
            );
            return None;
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

fn describe_members(description: &mut String, members: &[Member]) {
    for member in members {
        let target = &member.target;
        let effort = target
            .reasoning_effort
            .as_ref()
            .map_or("model default", |effort| effort.as_str());
        description.push_str(&format!(
            "\n`{}` ({}, {} / {}, reasoning effort {}). {}",
            member.id,
            member.capability.label(),
            target.provider,
            target.model,
            effort,
            member.capability.description(),
        ));
    }
}
