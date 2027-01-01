//! [ag] Delegation pair editor and per-chat picker.
use super::*;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Pair;
use codex_config::config_toml::delegation::Target;
use codex_protocol::config_types::ModeKind;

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
