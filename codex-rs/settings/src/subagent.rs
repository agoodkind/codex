//! [ag] Define Agent Teams menus and draft actions.
use super::*;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Member;
use codex_config::config_toml::delegation::Team;
use codex_config::config_toml::delegation::TeamTarget;
use codex_protocol::ThreadId;
use codex_protocol::config_types::ModeKind;
use std::collections::BTreeMap;

mod editor;
mod policy; // [ag]
pub use editor::*;
pub use policy::*;

#[derive(Clone, Copy)]
pub enum TeamRole {
    Coordinator,
    Subagent,
}

impl TeamRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Coordinator => "coordinator",
            Self::Subagent => "subagent",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    ImplementPlan,
    List(Option<ModeKind>),
    Switch(ModeKind),
    Access,
    Customize(bool, Access),
    SetAccess(Access),
    Close,
    Root(usize),
    Teams(TeamList, usize),
    NewTeam(TeamList),
    Edit(Draft, usize),
    Name(Draft),
    Named(Draft, String),
    PickCoordinator(Draft),
    AddMember(Draft),
    EditMember(MemberDraft, usize),
    PickMemberModel(MemberDraft),
    PickNewMemberModel(MemberDraft),
    Capability(MemberDraft),
    SetCapability(MemberDraft, Capability),
    SaveMember(MemberDraft),
    RemoveMember(MemberDraft),
    Save(Draft),
    Move(Draft, bool),
    ConfirmDelete(Draft),
    ReplaceDeleted(Draft),
    Delete(Draft, Option<String>),
    GlobalDefault,
    ProviderOverrides(usize),
    ProviderOverride(String, usize),
    SetGlobalDefault(String),
    SetProviderOverride(String, usize, Option<String>),
    Apply(ModeKind, Team),
    PlanMenu(ThreadId, Option<Team>, Option<Access>),
    ReturnToPlan(ThreadId, Option<Team>, Option<Access>),
    ReturnToPlanTeams(ThreadId, Option<Team>, Option<Access>),
    ReopenPlan(ThreadId),
    PlanAccess(ThreadId, Option<Team>, Access),
    ChoosePlanAccess(ThreadId, Option<Team>, Option<Access>),
    LaunchPlan(ThreadId, Team, Access),
}

#[derive(Clone, Debug)]
pub enum TeamList {
    Settings,
    Chat(ModeKind),
    Plan(ThreadId, Option<Team>, Option<Access>),
    GlobalDefault,
    ProviderOverrides,
    ProviderOverride(String, usize),
}

impl TeamList {
    pub fn open(self, selected: usize) -> Action {
        match self {
            Self::GlobalDefault => Action::GlobalDefault,
            Self::ProviderOverrides => Action::ProviderOverrides(selected),
            Self::ProviderOverride(provider, index) => Action::ProviderOverride(provider, index),
            list => Action::Teams(list, selected),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub team: Team,
    pub original: Option<Team>,
    pub list: TeamList,
    pub list_index: usize,
}

#[derive(Clone, Debug)]
pub struct MemberDraft {
    pub team: Draft,
    pub index: usize,
    pub member: Member,
}

pub type ProviderNames = BTreeMap<String, String>;

#[derive(Default)]
pub struct TeamLabels {
    pub providers: ProviderNames,
    pub models: BTreeMap<String, BTreeMap<String, String>>,
}

pub fn event(action: Action) -> Event {
    Event::Delegation(Box::new(action))
}

pub fn item(name: impl Into<String>, action: Action) -> Choice {
    row(name, event(action), false, true)
}

fn value(name: &str, description: String, action: Action) -> Choice {
    Choice {
        description: Some(description),
        ..item(name, action)
    }
}

fn team_name(config: &Delegation, id: Option<&str>) -> String {
    id.and_then(|id| config.teams.iter().find(|team| team.id == id))
        .map(|team| team.name.clone())
        .unwrap_or_else(|| "Choose a Team".into())
}

fn global_default_name(config: &Delegation) -> String {
    config
        .default_team
        .as_deref()
        .map_or_else(|| "Not Set".into(), |id| team_name(config, Some(id)))
}

pub fn menu(
    view_id: &'static str,
    title: &str,
    mut items: Vec<Choice>,
    selected: usize,
    back: Action,
) -> Menu {
    items.push(item("Back", back.clone()));
    let mut menu = view(Subagent, items);
    menu.view_id = view_id;
    menu.title = title.into();
    menu.initial_selected_idx = Some(selected.min(menu.items.len() - 1));
    if !matches!(back, Action::Close) {
        menu.on_cancel = Some(event(back));
    }
    menu
}

pub fn root(config: &Delegation, selected: usize) -> Menu {
    let default = global_default_name(config);
    let saved = config.teams.len();
    let overrides = config.provider_overrides.len();
    let mut result = menu(
        "delegation-settings",
        "Delegation",
        vec![
            value(
                "Agent Teams",
                if saved == 1 {
                    "1 saved team".into()
                } else {
                    format!("{saved} saved teams")
                },
                Action::List(None),
            ),
            value("Global Default", default, Action::GlobalDefault),
            value(
                "Provider Overrides",
                if overrides == 1 {
                    "1 override".into()
                } else {
                    format!("{overrides} overrides")
                },
                Action::ProviderOverrides(0),
            ),
            value("Coordination Level", config.access.label(), Action::Access),
        ],
        selected,
        Action::Close,
    );
    result.subtitle = Some(if saved == 0 {
        "Start with Agent Teams. A coordinator assigns tasks to the subagents on its team."
    } else {
        "Choose a default team and decide how much work the coordinator does. Use Provider Overrides to change teams by account."
    }.into());
    result
}

pub fn target_label(target: &TeamTarget, labels: &TeamLabels) -> String {
    let provider = labels
        .providers
        .get(&target.provider)
        .unwrap_or(&target.provider);
    let model = labels
        .models
        .get(&target.provider)
        .and_then(|models| models.get(&target.model))
        .unwrap_or(&target.model);
    let effort = match &target.reasoning_effort {
        Some(ReasoningEffort::XHigh) => "Extra High".into(),
        Some(ReasoningEffort::Custom(effort)) => effort.clone(),
        Some(effort) => {
            let mut chars = effort.as_str().chars();
            let first = chars.next().expect("built-in reasoning effort");
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        }
        None => "Model Default".into(),
    };
    format!("{provider} / {model} ({effort})")
}

fn team_summary(team: &Team, labels: &TeamLabels) -> String {
    let mut rows = vec![format!(
        "Coordinator: {}",
        target_label(&team.coordinator, labels)
    )];
    rows.extend(team.subagents.iter().map(|member| {
        format!(
            "{}: {}",
            member.capability.label(),
            target_label(&member.target, labels)
        )
    }));
    rows.join("\n")
}

pub fn list(
    config: &Delegation,
    current: Option<&Team>,
    list: TeamList,
    labels: &TeamLabels,
    selected: usize,
) -> Menu {
    let mut items = Vec::new();
    for (index, team) in config.teams.iter().enumerate() {
        let action = match &list {
            TeamList::Settings => Action::Edit(
                Draft {
                    team: team.clone(),
                    original: Some(team.clone()),
                    list: list.clone(),
                    list_index: index,
                },
                0,
            ),
            TeamList::Chat(mode) => Action::Apply(*mode, team.clone()),
            TeamList::Plan(thread, _, access) => {
                Action::ReturnToPlanTeams(*thread, Some(team.clone()), *access)
            }
            _ => unreachable!("preference screens have their own menus"),
        };
        let name = if config.default_team.as_ref() == Some(&team.id) {
            format!("{} (Global Default)", team.name)
        } else {
            team.name.clone()
        };
        items.push(Choice {
            is_current: current.is_some_and(|current| current.id == team.id),
            ..value(&name, team_summary(team, labels), action)
        });
    }
    items.push(item("New Team", Action::NewTeam(list.clone())));
    let (guidance, back) = match list {
        TeamList::Settings => (
            "Select a team to edit its members. Any provider can use any team.",
            Action::Root(0),
        ),
        TeamList::Chat(_) => (
            "Choose a team for this chat. Subagents already at work keep their models.",
            Action::Close,
        ),
        TeamList::Plan(thread, team, access) => (
            "Choose a team for this plan. Codex waits for confirmation before starting work.",
            Action::ReturnToPlanTeams(thread, team, access),
        ),
        _ => unreachable!("preference screens have their own menus"),
    };
    let mut result = menu("delegation-teams", "Agent Teams", items, selected, back);
    result.subtitle = Some(if config.teams.is_empty() {
        format!(
            "A team has one coordinator and one or more subagents. The first team becomes the global default.\n{}",
            Capability::ALL
                .map(|capability| format!("{}: {}", capability.label(), capability.description()))
                .join("\n")
        )
    } else {
        guidance.into()
    });
    result
}

pub fn plan(thread: ThreadId, team: Option<Team>, access: Option<Access>, selected: usize) -> Menu {
    let guidance = match (team.is_some(), access.is_some()) {
        (false, _) => "Open Agent Teams to choose or create a team for this plan.",
        (true, false) => "Choose how much work the coordinator should do, then review its tools.",
        (true, true) => "Select Implement Plan to leave Plan mode and start work with this team.",
    };
    let mut items = vec![
        value(
            "Agent Teams",
            team.as_ref()
                .map_or_else(|| "Choose a Team".into(), |team| team.name.clone()),
            Action::Teams(TeamList::Plan(thread, team.clone(), access), 0),
        ),
        value(
            "Coordination Level",
            access.map_or_else(|| "Choose a Level".into(), Access::label),
            Action::ChoosePlanAccess(thread, team.clone(), access),
        ),
    ];
    items.push(match (team, access) {
        (Some(team), Some(access)) => {
            item("Implement Plan", Action::LaunchPlan(thread, team, access))
        }
        (team, _) => Choice {
            disabled_reason: Some(
                if team.is_some() {
                    "Confirm a coordination level."
                } else {
                    "Choose an agent team."
                }
                .into(),
            ),
            ..item("Implement Plan", Action::Close)
        },
    });
    let mut result = menu(
        "delegation-implement-plan",
        "Delegation",
        items,
        selected,
        Action::ReopenPlan(thread),
    );
    result.subtitle = Some(guidance.into());
    result
}

pub fn choose_preference(
    config: &Delegation,
    provider: Option<(&str, usize)>,
    labels: &TeamLabels,
) -> Menu {
    let mut items = Vec::new();
    if config.teams.is_empty() {
        let destination = match provider {
            Some((id, index)) => TeamList::ProviderOverride(id.into(), index),
            None => TeamList::GlobalDefault,
        };
        items.push(item("New Team", Action::NewTeam(destination)));
    } else if let Some((id, index)) = provider {
        items.push(Choice {
            is_current: !config.provider_overrides.contains_key(id),
            ..value(
                "Use Global Default",
                global_default_name(config),
                Action::SetProviderOverride(id.into(), index, None),
            )
        });
    }
    for team in &config.teams {
        let (action, current) = match provider {
            Some((id, index)) => (
                Action::SetProviderOverride(id.into(), index, Some(team.id.clone())),
                config.provider_overrides.get(id),
            ),
            None => (
                Action::SetGlobalDefault(team.id.clone()),
                config.default_team.as_ref(),
            ),
        };
        items.push(Choice {
            is_current: current == Some(&team.id),
            ..value(&team.name, team_summary(team, labels), action)
        });
    }
    let selected = items
        .iter()
        .position(|item| item.is_current)
        .unwrap_or_default();
    let (title, back) = match provider {
        Some((id, index)) => (
            labels
                .providers
                .get(id)
                .map_or_else(|| id.into(), String::clone),
            Action::ProviderOverrides(index),
        ),
        None => ("Global Default".into(), Action::Root(1)),
    };
    let mut result = menu("delegation-team-preference", &title, items, selected, back);
    if config.teams.is_empty() {
        result.subtitle = Some("Create a team first. Codex uses it as the global default.".into());
    } else if provider.is_some() {
        result.subtitle = Some("Choose a team for this account. Select Use Global Default to follow future changes to the default team.".into());
    } else {
        result.subtitle =
            Some("Choose the team Codex uses when Delegation starts. Accounts with an override keep their own team.".into());
    }
    result
}

pub fn provider_overrides(config: &Delegation, providers: &ProviderNames, selected: usize) -> Menu {
    let mut items = Vec::new();
    if config.teams.is_empty() {
        items.push(item(
            "New Team",
            Action::NewTeam(TeamList::ProviderOverrides),
        ));
    } else {
        let default = global_default_name(config);
        for (index, (id, name)) in providers.iter().enumerate() {
            let preference = config.provider_overrides.get(id).map_or_else(
                || format!("Global Default ({default})"),
                |team| team_name(config, Some(team)),
            );
            items.push(value(
                name,
                preference,
                Action::ProviderOverride(id.clone(), index),
            ));
        }
    }
    let mut result = menu(
        "delegation-provider-overrides",
        "Provider Overrides",
        items,
        selected,
        Action::Root(2),
    );
    result.subtitle = Some(if config.teams.is_empty() {
        "Create a team first. Then choose which accounts use it."
    } else {
        "Select an account to change its team. Codex checks the chat’s account before entering Delegation."
    }.into());
    result
}

#[cfg(test)]
mod tests;
