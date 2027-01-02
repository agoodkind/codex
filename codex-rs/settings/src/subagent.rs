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
pub mod panel;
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
    Close,
    Panel,
    PanelFromModel,
    ReturnToPanel(usize),
    PanelTools,
    PanelLevel,
    PickPanelLevel(CoordinationLevel),
    PanelActivate,
    PanelExit,
    PanelTeam,
    PanelCancel,
    PanelDefault,
    PanelSetup(TeamList),
    ToolsToggle(usize, bool),
    ToolsBack,
    Root(usize),
    Teams(TeamList, usize),
    NewTeam(TeamList),
    Setup(setup::Step),
    SetupAccess(Team, CoordinationLevel, Access),
    SetupDone(Team),
    SetupLevels(Team, CoordinationLevel),
    Edit(Draft, usize),
    Name(Draft),
    Named(Draft, String),
    PickCoordinator(Draft),
    Roster(RosterDraft, usize),
    AddMember(RosterDraft),
    SaveMember(Draft),
    EditMember(MemberDraft, usize),
    PickMemberModel(MemberDraft),
    PickMemberEffort(MemberDraft, String),
    PickNewMemberModel(MemberDraft),
    Capability(MemberDraft),
    SetCapability(MemberDraft, Capability),
    RemoveMember(MemberDraft),
    UndoRemoval(RosterDraft),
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
    pub roster: RosterDraft,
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

fn saved_team_label(config: &Delegation, id: &str, labels: &TeamLabels) -> String {
    config
        .teams
        .iter()
        .find(|team| team.id == id)
        .map_or_else(|| "Choose a Team".into(), |team| team_label(team, labels))
}

fn global_default_label(config: &Delegation, labels: &TeamLabels) -> String {
    config.default_team.as_deref().map_or_else(
        || "Not Set".into(),
        |id| saved_team_label(config, id, labels),
    )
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

fn model_label(target: &TeamTarget, labels: &TeamLabels) -> String {
    let provider = labels
        .providers
        .get(&target.provider)
        .unwrap_or(&target.provider);
    format!("{provider} / {}", model_name(target, labels))
}

fn model_name<'a>(target: &'a TeamTarget, labels: &'a TeamLabels) -> &'a str {
    labels
        .models
        .get(&target.provider)
        .and_then(|models| models.get(&target.model))
        .unwrap_or(&target.model)
}

fn team_models(team: &Team, labels: &TeamLabels) -> String {
    let coordinator = model_name(&team.coordinator, labels);
    let subagents = subagent_models(team, labels);
    if subagents.is_empty() {
        coordinator.into()
    } else {
        format!("{coordinator} / {subagents}")
    }
}

fn subagent_models(team: &Team, labels: &TeamLabels) -> String {
    match team.subagents.as_slice() {
        [] => String::new(),
        [first] => model_name(&first.target, labels).into(),
        [first, second] => format!(
            "{}, {}",
            model_name(&first.target, labels),
            model_name(&second.target, labels),
        ),
        [first, rest @ ..] => format!(
            "{}, +{} more subagents",
            model_name(&first.target, labels),
            rest.len(),
        ),
    }
}

pub fn team_title(team: &Team, labels: &TeamLabels) -> String {
    let name = team.name.trim();
    let models = team_models(team, labels);
    if name.is_empty() {
        models
    } else {
        format!("{name} ({models})")
    }
}

pub fn team_label(team: &Team, labels: &TeamLabels) -> String {
    let name = team.name.trim();
    if name.is_empty() {
        team_models(team, labels)
    } else {
        name.into()
    }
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
    value(
        name,
        model_label(&team.coordinator, labels),
        subagent_models(team, labels),
        action,
    )
}

fn team_creation(list: &TeamList) -> [Choice; 2] {
    [
        describe(
            item("New Team", Action::NewTeam(list.clone())),
            "Choose a coordinator and subagents.",
        ),
        describe(
            item("Set Up With Codex", Action::PanelSetup(list.clone())),
            "Answer questions for a recommendation.",
        ),
    ]
}

pub fn list(
    config: &Delegation,
    current: Option<&Team>,
    list: TeamList,
    labels: &TeamLabels,
    selected: usize,
    active: bool,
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
        let is_default = config.default_team.as_ref() == Some(&team.id);
        items.push(Choice {
            is_current: current.is_some_and(|current| current.id == team.id),
            ..match &list {
                TeamList::Settings => Choice {
                    value: is_default.then(|| "Global Default".into()),
                    description: Some(team_models(team, labels)),
                    ..item(team_label(team, labels), action)
                },
                TeamList::Chat(_) => team_choice(&team_label(team, labels), team, labels, action),
                TeamList::Plan(..) => {
                    let mut name = team_title(team, labels);
                    if is_default {
                        name.push_str(" (Global Default)");
                    }
                    Choice {
                        details: team_roster(team, labels),
                        ..item(name, action)
                    }
                }
                _ => unreachable!("preference screens have their own menus"),
            }
        });
    }
    items.extend(team_creation(&list));
    let (title, guidance, back, columns) = match list {
        TeamList::Settings => (
            "Manage Teams",
            "Chats use changes the next time they select a team. Work in progress continues.",
            Action::Root(0),
            Some(("Team", "Default", "Models")),
        ),
        TeamList::Chat(_) if active => (
            "Switch Teams",
            "Switching providers shares this chat’s history. Running agents finish their tasks.",
            Action::ReturnToPanel(0),
            Some(TEAM_COLUMNS),
        ),
        TeamList::Chat(_) => (
            "Choose a Team",
            "This chat uses the selected team when it enters Delegation.",
            Action::ReturnToPanel(0),
            Some(TEAM_COLUMNS),
        ),
        TeamList::Plan(thread, team, access) => (
            "Agent Teams",
            "Choose a team for this plan. Codex waits for confirmation before starting work.",
            Action::ReturnToPlanTeams(thread, team, access),
            None,
        ),
        _ => unreachable!("preference screens have their own menus"),
    };
    let mut result = menu("delegation-teams", title, items, selected, back);
    result.subtitle = Some(if config.teams.is_empty() {
        "The first team becomes the global default for Delegation.".into()
    } else {
        result.columns = columns;
        guidance.into()
    });
    result
}

pub fn plan(
    thread: ThreadId,
    team: Option<Team>,
    access: Option<Access>,
    labels: &TeamLabels,
    selected: usize,
) -> Menu {
    let mut items = vec![
        value(
            "Agent Teams",
            team.as_ref()
                .map_or_else(|| "Choose a Team".into(), |team| team_title(team, labels)),
            "Choose which agents implement the plan.",
            Action::Teams(TeamList::Plan(thread, team.clone(), access), 0),
        ),
        value(
            "Delegation Level",
            access.map_or_else(
                || "Choose a Level".into(),
                |access| access.level.label().into(),
            ),
            "Set how much work the coordinator delegates.",
            Action::ChoosePlanAccess(thread, team.clone(), access),
        ),
    ];
    if let Some(access) = access {
        items.push(value(
            "Allowed Tools",
            allowed_tools_label(access),
            "Choose which tools the coordinator can use for this plan.",
            Action::PlanAccess(thread, team.clone(), access),
        ));
    }
    items.push(match (team, access) {
        (Some(team), Some(access)) => describe(
            item("Implement Plan", Action::LaunchPlan(thread, team, access)),
            "Start implementation with this team.",
        ),
        (team, _) => {
            let reason = if team.is_some() {
                "Choose a delegation level first."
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
    result.subtitle = Some("An agent team can implement this plan together. The delegation level determines how the team divides the work.".into());
    result.note = Some("Work begins when you select Implement Plan.".into());
    describe_back(&mut result, "Return to Plan mode.");
    result
}

pub fn allowed_tools_label(access: Access) -> String {
    let tools = [
        (access.inspect, "Inspect Files"),
        (access.web, "Search the Web"),
        (access.commands, "Run Commands and Edit Files"),
    ]
    .into_iter()
    .filter_map(|(enabled, label)| enabled.then_some(label))
    .collect::<Vec<_>>();
    if tools.is_empty() {
        "None".into()
    } else {
        tools.join(", ")
    }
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
                global_default_label(config, labels),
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
            ..team_choice(&team_label(team, labels), team, labels, action)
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
        result.subtitle = Some(format!(
            "This team applies the next time a chat with {title} enters Delegation."
        ));
    } else {
        result.subtitle = Some(
            "Chats use this team when they enter Delegation unless their provider has an override."
                .into(),
        );
    }
    result
}

pub fn provider_overrides(config: &Delegation, labels: &TeamLabels, selected: usize) -> Menu {
    let mut items = Vec::new();
    if config.teams.is_empty() {
        items.push(item(
            "New Team",
            Action::NewTeam(TeamList::ProviderOverrides),
        ));
    } else {
        let default = global_default_label(config, labels);
        for (index, (id, name)) in labels.providers.iter().enumerate() {
            let (team, preference) = config.provider_overrides.get(id).map_or_else(
                || (default.clone(), "Global Default"),
                |team| (saved_team_label(config, team, labels), "Override"),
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
    result.subtitle = Some(if config.teams.is_empty() {
        "The first team becomes the global default for Delegation.".into()
    } else {
        result.columns = Some(("Provider", "Team", "Preference"));
        "A provider override applies the next time a chat with that provider enters Delegation."
            .into()
    });
    result
}

#[cfg(test)]
mod tests;
