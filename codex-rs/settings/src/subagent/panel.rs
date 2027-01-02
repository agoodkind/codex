//! [ag] Keep the proposed mode separate from the chat until activation.
use super::*;

#[derive(Clone, Copy)]
pub enum Origin {
    Chat,
    Config,
    Model,
}

pub const ALL_CHATS_START: usize = 3;

pub struct Panel {
    pub origin: Origin,
    pub team: Option<Team>,
    pub inherit_team: bool,
    pub access: Access,
    pub inherit: bool,
}

#[derive(Clone)]
pub enum Tools {
    Chat,
    Global,
    Plan(ThreadId, Option<Team>),
    Setup(Team, CoordinationLevel),
}

pub struct Permissions {
    pub scope: Tools,
    pub access: Access,
}

impl Permissions {
    pub fn toggle(&self, index: usize, enabled: bool) -> Access {
        let mut access = self.access;
        match index {
            0 => access.inspect = enabled,
            1 => access.web = enabled,
            2 => access.commands = enabled,
            _ => unreachable!("permission row"),
        }
        access
    }
}

impl Panel {
    pub fn menu(
        &self,
        config: &Delegation,
        labels: &TeamLabels,
        mode: ModeKind,
        selected: Option<usize>,
    ) -> Menu {
        let active = mode.is_delegation();
        if config.teams.is_empty() && !active {
            let mut view = menu(
                "delegation-panel",
                "Delegation",
                team_creation(&TeamList::Chat(self.access.mode())).into(),
                selected.unwrap_or(0),
                Action::PanelCancel,
            );
            view.subtitle = Some(
                "Create a team to use Delegation. The first team becomes the global default."
                    .into(),
            );
            return view;
        }

        let team = self.team.as_ref().map(|team| team_label(team, labels));
        let mut choices = vec![
            setting(
                "Team",
                team.clone().unwrap_or_else(|| "Choose a Team".into()),
                if active {
                    "Switch teams for this chat."
                } else {
                    "Choose which team to use."
                },
                Action::PanelTeam,
            ),
            setting(
                "Delegation Level",
                self.access.level.label().into(),
                "Choose how much work to delegate.",
                Action::PanelLevel,
            ),
            setting(
                "Allowed Tools",
                allowed_tools_label(self.access),
                "Choose tools for the coordinator.",
                Action::PanelTools,
            ),
        ];
        choices[0].section = Some("This Chat".into());
        if !config.teams.is_empty() {
            let mut all_chats = [
                setting(
                    "Manage Teams",
                    quantity(config.teams.len(), "team"),
                    "Create, edit, or delete a team.",
                    Action::List(None),
                ),
                setting(
                    "Global Default",
                    global_default_label(config, labels),
                    "Use this team by default.",
                    Action::GlobalDefault,
                ),
                setting(
                    "Provider Overrides",
                    quantity(config.provider_overrides.len(), "override"),
                    "Choose a team for a specific provider.",
                    Action::ProviderOverrides(0),
                ),
                setting(
                    "Default Level",
                    config.access.level.label().into(),
                    "Set the starting level for all teams.",
                    Action::Access,
                ),
            ];
            all_chats[0].section = Some("All Chats".into());
            choices.extend(all_chats);
        }
        let primary = if !active && team.is_some() {
            choices.len()
        } else {
            0
        };
        choices.push(if active {
            describe(
                item("Exit Delegation Mode", Action::PanelExit),
                "Return to Default mode.",
            )
        } else {
            describe(
                item("Enter Delegation Mode", Action::PanelActivate),
                "Use this team in this chat.",
            )
        });
        let mut view = menu(
            "delegation-panel",
            "Delegation",
            choices,
            selected.unwrap_or(primary),
            Action::PanelCancel,
        );
        view.columns = Some(("", "Current Value", "Description"));
        view.subtitle = Some(match (active, self.team.as_ref(), team) {
            (true, Some(team), Some(name)) if config.teams.is_empty() => format!(
                "{} coordinates {name}. Choose Team to create a saved team.",
                model_name(&team.coordinator, labels),
            ),
            (true, Some(team), Some(name)) => format!(
                "{} coordinates {name}. Choose Team to switch or Manage Teams to edit the roster.",
                model_name(&team.coordinator, labels),
            ),
            (true, _, _) => "Choose a team for this chat.".into(),
            (false, _, _) => format!(
                "This chat stays in {} mode until you select Enter Delegation Mode.",
                mode.display_name(),
            ),
        });
        view
    }
}

fn setting(name: &str, current: String, description: &str, action: Action) -> Choice {
    value(name, format!("{current} ›"), description, action)
}

fn quantity(count: usize, singular: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {singular}{suffix}")
}
