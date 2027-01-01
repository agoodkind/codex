//! [ag] Delegation pair editor and per-chat picker.
use super::*;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Pair;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Target;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::MultiAgentVersion;
use color_eyre::eyre::ensure;
use color_eyre::eyre::eyre;

#[derive(Clone, Debug)]
pub enum Action {
    ImplementPlan,
    List(Option<ModeKind>),
    Switch(ModeKind),
    Apply(Launch, Pair),
    Edit(Draft),
    Providers(Draft, bool),
    Models(Draft, bool, String),
    Save(Draft),
    Move(usize, usize),
    Delete(usize),
    Access,
    Customize(bool, Access),
    SetAccess(Access),
}

#[derive(Clone, Copy, Debug)]
pub enum Launch {
    Select(ModeKind),
    Implement(codex_protocol::ThreadId),
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub index: Option<usize>,
    pub enter: Option<Launch>,
    pub coordinator: Target,
    pub subagent: Option<Target>,
}

pub fn event(action: Action) -> Event {
    Event::Delegation(Box::new(action))
}
pub fn item(name: impl Into<String>, action: Action) -> Choice {
    row(name, event(action), false, true)
}
pub fn menu(title: &str, items: Vec<Choice>) -> Menu {
    let mut menu = view(Subagent, items);
    menu.title = title.into();
    menu
}

pub fn root(config: &Delegation) -> Menu {
    menu(
        "Delegation",
        vec![
            item(
                format!("Model pairs ({})", config.pairs.len()),
                Action::List(None),
            ),
            item(
                format!("Coordination level: {}", config.access.label()),
                Action::Access,
            ),
        ],
    )
}

pub fn label(target: &Target) -> String {
    format!("{} / {}", target.provider, target.model)
}

pub fn list(
    config: &Delegation,
    current: Option<&Pair>,
    enter: Option<Launch>,
    target: Target,
    providers: &[String],
    failed: Option<&Pair>,
) -> Menu {
    let mut items = Vec::new();
    for (index, pair) in config.pairs.iter().enumerate() {
        let missing = [&pair.coordinator, &pair.subagent]
            .into_iter()
            .find(|t| !providers.contains(&t.provider));
        let edit = Action::Edit(Draft {
            index: Some(index),
            enter,
            coordinator: pair.coordinator.clone(),
            subagent: Some(pair.subagent.clone()),
        });
        let action = match (enter, missing) {
            (Some(mode), None) if failed != Some(pair) => Action::Apply(mode, pair.clone()),
            _ => edit,
        };
        let default = if index == 0 { " (default)" } else { "" };
        items.push(Choice {
            is_current: current == Some(pair),
            description: missing.map(|t| format!("{} is unavailable. Edit this pair.", t.provider)),
            ..item(
                format!(
                    "{}  ->  {}{default}",
                    label(&pair.coordinator),
                    label(&pair.subagent)
                ),
                action,
            )
        });
    }
    items.push(item(
        "Create pair",
        Action::Edit(Draft {
            index: None,
            enter,
            coordinator: target,
            subagent: None,
        }),
    ));
    let mut result = menu("Model pairs", items);
    result.subtitle = Some("Coordinator -> Subagent".into());
    result
}

#[cfg(test)]
mod tests;

pub fn edit(draft: Draft, count: usize) -> Menu {
    let mut items = vec![
        item(
            format!("Coordinator: {}", label(&draft.coordinator)),
            Action::Providers(draft.clone(), true),
        ),
        item(
            format!(
                "Subagent: {}",
                draft
                    .subagent
                    .as_ref()
                    .map(label)
                    .unwrap_or_else(|| "Choose model".into())
            ),
            Action::Providers(draft.clone(), false),
        ),
    ];
    if draft.subagent.is_some() {
        items.push(item("Save pair", Action::Save(draft.clone())));
    }
    if let Some(index) = draft.index {
        if index > 0 {
            items.push(item("Move up", Action::Move(index, index - 1)));
        }
        if index + 1 < count {
            items.push(item("Move down", Action::Move(index, index + 1)));
        }
        items.push(item("Delete pair", Action::Delete(index)));
    }
    let mut result = menu(
        if draft.index.is_some() {
            "Edit pair"
        } else {
            "Create pair"
        },
        items,
    );
    if draft.subagent.is_none() {
        result.initial_selected_idx = Some(1);
    }
    result
}

pub enum Edit {
    Access(Access),
    Pairs(Vec<Pair>),
}

impl Edit {
    pub fn setting(&self) -> serde_json::Result<(&'static str, serde_json::Value)> {
        match self {
            Self::Access(access) => Ok(("delegation.access", serde_json::to_value(access)?)),
            Self::Pairs(pairs) => Ok(("delegation.pairs", serde_json::to_value(pairs)?)),
        }
    }

    pub fn apply(self, config: &mut Delegation) {
        match self {
            Self::Access(access) => config.access = access,
            Self::Pairs(pairs) => config.pairs = pairs,
        }
    }

    pub fn reorder(
        config: &Delegation,
        index: usize,
        to: Option<usize>,
    ) -> color_eyre::Result<Self> {
        let mut pairs = config.pairs.clone();
        ensure!(index < pairs.len(), "Reopen the pair list.");
        if let Some(to) = to {
            ensure!(to < pairs.len(), "Reopen the pair list.");
            pairs.swap(index, to);
        } else {
            pairs.remove(index);
        }
        Ok(Self::Pairs(pairs))
    }
}

impl Draft {
    pub fn save(self, config: &Delegation) -> color_eyre::Result<(Edit, Pair)> {
        let pair = Pair {
            coordinator: self.coordinator,
            subagent: self
                .subagent
                .ok_or_else(|| eyre!("Choose a subagent model."))?,
        };
        let mut pairs = config.pairs.clone();
        if let Some(index) = self.index {
            *pairs
                .get_mut(index)
                .ok_or_else(|| eyre!("Reopen the pair list."))? = pair.clone();
        } else {
            pairs.push(pair.clone());
        }
        Ok((Edit::Pairs(pairs), pair))
    }
}

fn eligible(model: &ModelPreset) -> bool {
    model.show_in_picker && model.multi_agent_version != Some(MultiAgentVersion::Disabled)
}

pub fn models(
    draft: Draft,
    main: bool,
    provider: String,
    models: Vec<ModelPreset>,
) -> color_eyre::Result<Menu> {
    let items = models
        .into_iter()
        .filter(eligible)
        .map(|model| {
            let mut draft = draft.clone();
            let target = Target {
                provider: provider.clone(),
                model: model.model,
            };
            if main {
                draft.coordinator = target;
            } else {
                draft.subagent = Some(target);
            }
            item(model.display_name, Action::Edit(draft))
        })
        .collect::<Vec<_>>();
    ensure!(
        !items.is_empty(),
        "This account does not offer models for Delegation."
    );
    let mut menu = menu("Choose model", items);
    menu.is_searchable = true;
    Ok(menu)
}

pub fn validate_target(
    target: &Target,
    models: &[ModelPreset],
) -> color_eyre::Result<ReasoningEffort> {
    models
        .iter()
        .find(|preset| preset.model == target.model && eligible(preset))
        .map(|preset| preset.default_reasoning_effort.clone())
        .ok_or_else(|| eyre!("{} is unavailable. Edit this pair.", label(target)))
}

pub fn select_pair(
    pair: Pair,
    current: Target,
    effort: Option<ReasoningEffort>,
    mode: ModeKind,
    previous: Option<&Selection>,
) -> Selection {
    if mode.is_delegation()
        && let Some(old) = previous
    {
        return Selection {
            pair,
            previous: old.previous.clone(),
            effort: old.effort.clone(),
        };
    }
    Selection {
        pair,
        previous: current,
        effort,
    }
}
