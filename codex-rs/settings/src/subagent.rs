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
use codex_protocol::delegation::CoordinationLevel;
use std::collections::BTreeMap;

mod editor;
mod policy;
pub mod recommendation;
pub mod setup; // [ag]
pub use editor::*;
pub use policy::*;

const TEAM_COLUMNS: (&str, &str, &str) = ("Team", "Coordinator", "Subagents");
pub const MODEL_COLUMNS: (&str, &str, &str) =
    ("Model", "Default Effort", "Available Reasoning Levels");
const COORDINATOR_DESCRIPTION: &str = "Assigns tasks and reviews results.";

#[derive(Clone, Copy)]
pub enum TeamRole {
    Coordinator,
    Subagent,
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
    Setup(setup::Step),
    SetupAccess(Team, CoordinationLevel, Access),
    SaveSetupAccess(Team, CoordinationLevel, Access),
    SetupDone(Team),
    SetupLevels(Team, CoordinationLevel),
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
    ConfirmReplacement(Draft, String),
    Delete(Draft, Box<Deletion>),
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
    Guided(CoordinationLevel),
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
            Self::Guided(_) => Action::Setup(setup::Step::Review),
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

fn value(name: &str, value: String, description: impl Into<String>, action: Action) -> Choice {
    Choice {
        value: Some(value),
        description: Some(description.into()),
        ..item(name, action)
    }
}

fn describe(choice: Choice, description: impl Into<String>) -> Choice {
    Choice {
        description: Some(description.into()),
        ..choice
    }
}

fn describe_back(menu: &mut Menu, description: &str) {
    if let Some(back) = menu.items.last_mut() {
        back.description = Some(description.into());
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
                "Create and manage teams of agents.",
                Action::List(None),
            ),
            value(
                "Global Default",
                default,
                "Choose which team Codex uses by default.",
                Action::GlobalDefault,
            ),
            value(
                "Provider Overrides",
                if overrides == 1 {
                    "1 override".into()
                } else {
                    format!("{overrides} overrides")
                },
                "Choose a different team for each provider.",
                Action::ProviderOverrides(0),
            ),
            value(
                "Coordination Level",
                config.access.label(),
                "Set how much work the coordinator delegates.",
                Action::Access,
            ),
        ],
        selected,
        Action::Close,
    );
    result.subtitle = Some("In Delegation mode, multiple agents work together as a team. One agent acts as the coordinator and assigns tasks to the others.".into());
    result
}

fn model_label(target: &TeamTarget, labels: &TeamLabels) -> String {
    let provider = labels
        .providers
        .get(&target.provider)
        .unwrap_or(&target.provider);
    let model = labels
        .models
        .get(&target.provider)
        .and_then(|models| models.get(&target.model))
        .unwrap_or(&target.model);
    format!("{provider} / {model}")
}

pub fn target_label(target: &TeamTarget, labels: &TeamLabels) -> String {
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
    format!("{} ({effort})", model_label(target, labels))
}

fn capability_description(capability: Capability) -> &'static str {
    match capability {
        Capability::Speed => "Handles quick and simple tasks.",
        Capability::Balanced => "Handles everyday coding tasks.",
        Capability::Deep => "Handles complex problems.",
    }
}

fn team_roster(team: &Team, labels: &TeamLabels) -> Vec<(String, String, String)> {
    let mut roster = vec![(
        "Coordinator".into(),
        target_label(&team.coordinator, labels),
        COORDINATOR_DESCRIPTION.into(),
    )];
    roster.extend(team.subagents.iter().map(|member| {
        (
            member.capability.label().into(),
            target_label(&member.target, labels),
            capability_description(member.capability).into(),
        )
    }));
    roster
}

fn team_choice(name: &str, team: &Team, labels: &TeamLabels, action: Action) -> Choice {
    let count = team.subagents.len();
    let subagents = if count == 1 {
        "1 subagent".into()
    } else {
        format!("{count} subagents")
    };
    value(
        name,
        model_label(&team.coordinator, labels),
        subagents,
        action,
    )
}

pub fn list(
    config: &Delegation,
    current: Option<&Team>,
    list: TeamList,
    labels: &TeamLabels,
    selected: usize,
) -> Menu {
    let is_chat = matches!(list, TeamList::Chat(_));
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
            ..if is_chat {
                team_choice(&name, team, labels, action)
            } else {
                Choice {
                    details: team_roster(team, labels),
                    ..item(name, action)
                }
            }
        });
    }
    if matches!(list, TeamList::Settings) {
        items.push(describe(
            item(
                "Set Up With Codex",
                Action::Setup(setup::Step::Start(String::new())),
            ),
            "Answer a few questions to get a recommendation.",
        ));
        items.push(describe(
            item("New Team", Action::NewTeam(list.clone())),
            "Choose each agent and its model manually.",
        ));
    } else {
        items.push(item("New Team", Action::NewTeam(list.clone())));
    }
    let (guidance, back) = match list {
        TeamList::Settings => (
            "A team has one coordinator and one or more subagents. The coordinator assigns work to each subagent.",
            Action::Root(0),
        ),
        TeamList::Chat(_) => (
            "Switching teams changes the coordinator and the models available for new assignments. Existing subagents continue their work with their original models.",
            Action::Close,
        ),
        TeamList::Plan(thread, team, access) => (
            "Choose a team for this plan. Codex waits for confirmation before starting work.",
            Action::ReturnToPlanTeams(thread, team, access),
        ),
        _ => unreachable!("preference screens have their own menus"),
    };
    let mut result = menu("delegation-teams", "Agent Teams", items, selected, back);
    result.subtitle = Some(guidance.into());
    if config.teams.is_empty() {
        result.note = Some("The first team becomes the global default for Delegation.".into());
    } else if is_chat {
        result.columns = Some(TEAM_COLUMNS);
        result.note = Some(
            "The new team takes over immediately. This selection applies only to the current chat."
                .into(),
        );
    }
    result
}

pub fn plan(thread: ThreadId, team: Option<Team>, access: Option<Access>, selected: usize) -> Menu {
    let mut items = vec![
        value(
            "Agent Teams",
            team.as_ref()
                .map_or_else(|| "Choose a Team".into(), |team| team.name.clone()),
            "Choose which agents implement the plan.",
            Action::Teams(TeamList::Plan(thread, team.clone(), access), 0),
        ),
        value(
            "Coordination Level",
            access.map_or_else(|| "Choose a Level".into(), Access::label),
            "Set how much work the coordinator delegates.",
            Action::ChoosePlanAccess(thread, team.clone(), access),
        ),
    ];
    items.push(match (team, access) {
        (Some(team), Some(access)) => describe(
            item("Implement Plan", Action::LaunchPlan(thread, team, access)),
            "Start implementation with this team.",
        ),
        (team, _) => {
            let reason = if team.is_some() {
                "Confirm a coordination level first."
            } else {
                "Choose an agent team first."
            };
            Choice {
                disabled_reason: Some(reason.into()),
                ..describe(item("Implement Plan", Action::Close), reason)
            }
        }
    });
    let mut result = menu(
        "delegation-implement-plan",
        "Delegation",
        items,
        selected,
        Action::ReopenPlan(thread),
    );
    result.subtitle = Some("An agent team can implement this plan together. The coordination level determines how the team divides the work.".into());
    result.note = Some("Work begins when you select Implement Plan.".into());
    describe_back(&mut result, "Return to Plan mode.");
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
                "Follow changes to the global default.",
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
            ..team_choice(&team.name, team, labels, action)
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
    if !config.teams.is_empty() && provider.is_none() {
        result.columns = Some(TEAM_COLUMNS);
    }
    if config.teams.is_empty() {
        result.subtitle = Some("Create a team first. Codex uses it as the global default.".into());
    } else if provider.is_some() {
        let article = if title.starts_with(['a', 'e', 'i', 'o', 'u', 'A', 'E', 'I', 'O', 'U']) {
            "an"
        } else {
            "a"
        };
        result.subtitle = Some(format!(
            "Codex uses this team when {article} {title} chat enters Delegation. The team can include models from any provider."
        ));
        result.note =
            Some("Changes apply the next time a chat with this provider enters Delegation.".into());
    } else {
        result.subtitle = Some("The global default is the team Codex uses when entering Delegation. Individual providers can use a different team.".into());
        result.note = Some("Changes apply the next time a chat enters Delegation.".into());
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
            let (team, preference) = config.provider_overrides.get(id).map_or_else(
                || (default.clone(), "Global Default"),
                |team| (team_name(config, Some(team)), "Override"),
            );
            items.push(value(
                name,
                team,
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
    if config.teams.is_empty() {
        result.note = Some("The first team becomes the global default for Delegation.".into());
    } else {
        result.columns = Some(("Provider", "Team", "Preference"));
        result.note =
            Some("Changes apply the next time a chat with that provider enters Delegation.".into());
    }
    result.subtitle = Some("A provider override lets chats with a particular provider use a different team. Other providers continue to use the global default.".into());
    result
}

#[cfg(test)]
mod tests;
