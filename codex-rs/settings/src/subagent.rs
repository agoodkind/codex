//! [ag] Save the account, model and rule together after the final selection.

use super::*;
use codex_config::config_toml::SubagentModel;
use codex_config::config_toml::SubagentModelMode as Mode;

pub(super) fn label(mode: Option<Mode>) -> &'static str {
    match mode {
        None => "Automatic",
        Some(Mode::Prefer) => "Prefer",
        Some(Mode::Default) => "Default",
        Some(Mode::Force) => "Force",
    }
}

pub fn providers(
    current: Option<&SubagentModel>,
    choices: Result<Vec<(String, String)>, String>,
) -> Menu {
    let mut items = vec![Choice {
        description: Some("Use the existing subagent settings".into()),
        ..row(
            label(None),
            Event::SaveSubagent(None),
            current.is_none(),
            true,
        )
    }];
    let notice = match choices {
        Ok(accounts) => {
            for (id, name) in accounts {
                let selected = current.is_some_and(|choice| choice.provider == id);
                items.push(Choice {
                    dismiss_parent_on_child_accept: true,
                    ..row(
                        format!("{name} ({id})"),
                        Event::PickModel(Subagent, id),
                        selected,
                        false,
                    )
                });
            }
            current.map(|choice| {
                format!(
                    "{} · {} · {}",
                    label(Some(choice.mode)),
                    choice.provider,
                    choice.model
                )
            })
        }
        Err(err) => Some(err),
    };
    let mut params = view(Subagent, items);
    params.subtitle =
        notice.or_else(|| Some("Choose an account for new subagents in every chat.".into()));
    params
}

pub fn models(
    current: Option<&SubagentModel>,
    provider: String,
    choices: Result<Vec<ModelPreset>, String>,
) -> Menu {
    let mut items = Vec::new();
    let notice = match choices {
        Ok(models) => {
            for preset in models.into_iter().filter(|model| {
                model.show_in_picker
                    && model.multi_agent_version
                        != Some(codex_protocol::protocol::MultiAgentVersion::Disabled)
            }) {
                let selected = current.is_some_and(|choice| {
                    choice.provider == provider && choice.model == preset.model
                });
                items.push(Choice {
                    search_value: Some(format!("{} {}", preset.display_name, preset.model)),
                    description: (preset.display_name != preset.model)
                        .then(|| preset.model.clone()),
                    dismiss_parent_on_child_accept: true,
                    ..row(
                        preset.display_name,
                        Event::PickRule(provider.clone(), preset.model),
                        selected,
                        false,
                    )
                });
            }
            items
                .is_empty()
                .then(|| "This account does not offer subagent models.".to_owned())
        }
        Err(err) => Some(err),
    };
    let mut params = view(Subagent, items);
    params.view_id = "fork-subagent-model";
    params.title = format!("Subagent model for {provider}");
    params.is_searchable = true;
    params.subtitle = notice;
    params
}

pub fn rules(current: Option<&SubagentModel>, provider: String, model: String) -> Menu {
    let items = [
        (Mode::Prefer, "Suggest this model to the parent"),
        (
            Mode::Default,
            "Use this model when the parent skips the choice",
        ),
        (Mode::Force, "Always use this model and hide the choice"),
    ]
    .into_iter()
    .map(|(mode, description)| {
        let choice = SubagentModel {
            provider: provider.clone(),
            model: model.clone(),
            mode,
        };
        let selected = current == Some(&choice);
        Choice {
            description: Some(description.into()),
            ..row(
                label(Some(mode)),
                Event::SaveSubagent(Some(choice)),
                selected,
                true,
            )
        }
    })
    .collect();
    let mut params = view(Subagent, items);
    params.view_id = "fork-subagent-rule";
    params.subtitle = Some(format!("{provider} · {model} · All chats"));
    params
}
