//! [ag] Keep plan choices local until the operator selects Implement Plan.
use super::*;

pub const VIEW_ID: &str = "delegation-implement-plan";

#[derive(Clone, Copy)]
pub enum Tool {
    Inspect,
    Web,
    Commands,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Inspect, Self::Web, Self::Commands];

    pub fn label(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect Files",
            Self::Web => "Search the Web",
            Self::Commands => "Run Commands and Edit Files",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Inspect => "Read files and search the workspace.",
            Self::Web => "Look up information online.",
            Self::Commands => "Execute commands and modify files.",
        }
    }

    pub fn enabled(self, access: Access) -> bool {
        match self {
            Self::Inspect => access.inspect,
            Self::Web => access.web,
            Self::Commands => access.commands,
        }
    }

    pub fn set(self, access: &mut Access, enabled: bool) {
        match self {
            Self::Inspect => access.inspect = enabled,
            Self::Web => access.web = enabled,
            Self::Commands => access.commands = enabled,
        }
    }
}

pub fn level_description(level: CoordinationLevel) -> &'static str {
    match level {
        CoordinationLevel::Delegate => "Assigns all work to subagents.",
        CoordinationLevel::Review => "Checks results and requests corrections.",
        CoordinationLevel::Help => "Handles smaller tasks directly.",
        CoordinationLevel::Share => "Splits the work evenly with subagents.",
    }
}

pub struct Plan {
    thread: ThreadId,
    team: Option<Team>,
    team_label: String,
    details: Vec<(String, String, String)>,
    access: Option<Access>,
    pub error: Option<String>,
    pub edit: Option<Draft>,
}

impl Plan {
    pub fn new(
        thread: ThreadId,
        team: Option<Team>,
        access: Option<Access>,
        labels: &TeamLabels,
    ) -> Self {
        let mut details = Vec::new();
        let team_label = if let Some(team) = &team {
            details.push((
                "Coordinator".into(),
                target_label(&team.coordinator, labels),
                String::new(),
            ));
            for (index, member) in team.subagents.iter().enumerate() {
                let role = if index == 0 { "Subagents" } else { "" };
                details.push((
                    role.into(),
                    target_label(&member.target, labels),
                    String::new(),
                ));
            }
            format!("{} ›", team_label(team, labels))
        } else {
            "Choose a Team ›".into()
        };
        Self {
            thread,
            team,
            team_label,
            details,
            access,
            error: None,
            edit: None,
        }
    }

    pub fn change(&mut self, row: usize) -> bool {
        let Some(index) = row.checked_sub(1) else {
            return false;
        };
        if let Some(&level) = CoordinationLevel::ALL.get(index) {
            if self.access.is_none_or(|current| current.level != level) {
                self.access = Some(level.suggested());
            }
        } else if let Some(&tool) = Tool::ALL.get(index - CoordinationLevel::ALL.len())
            && let Some(access) = self.access.as_mut()
        {
            let enabled = !tool.enabled(*access);
            tool.set(access, enabled);
        } else {
            return false;
        }
        true
    }

    pub fn menu(&self, selected: usize) -> Menu {
        let list = TeamList::Plan(self.thread, self.team.clone(), self.access);
        let mut items = vec![Choice {
            details: self.details.clone(),
            value: Some(self.team_label.clone()),
            ..item("Team", Action::Teams(list, 0))
        }];
        for level in CoordinationLevel::ALL {
            let checked = self.access.is_some_and(|a| a.level == level);
            let marker = if checked { "(x)" } else { "( )" };
            items.push(Choice {
                section: (level == CoordinationLevel::Delegate).then(|| "Delegation Level".into()),
                ..describe(
                    item(format!("{marker} {}", level.label()), Action::Close),
                    level_description(level),
                )
            });
        }
        for (index, tool) in Tool::ALL.into_iter().enumerate() {
            let marker = if self.access.is_some_and(|a| tool.enabled(a)) {
                "[x]"
            } else {
                "[ ]"
            };
            items.push(Choice {
                section: (index == 0).then(|| "Allowed Tools".into()),
                disabled_reason: self.access.is_none().then(|| tool.description().into()),
                ..describe(
                    item(format!("{marker} {}", tool.label()), Action::Close),
                    tool.description(),
                )
            });
        }
        if let Some(edit) = &self.edit {
            let mut edit = edit.clone();
            edit.list = TeamList::Plan(self.thread, self.team.clone(), self.access);
            items.push(item("Edit Team", Action::Edit(edit, 0)));
        }
        items.push(match (&self.team, self.access) {
            (Some(team), Some(access)) => item(
                "Implement Plan",
                Action::LaunchPlan(self.thread, team.clone(), access),
            ),
            _ => Choice {
                disabled_reason: Some(
                    if self.team.is_none() {
                        "Choose a team first."
                    } else {
                        "Choose a delegation level first."
                    }
                    .into(),
                ),
                ..item("Implement Plan", Action::Close)
            },
        });
        let mut menu = menu(
            VIEW_ID,
            "Implement Plan With Subagents",
            items,
            selected,
            Action::ReopenPlan(self.thread),
        );
        menu.subtitle = Some(self.error.clone().unwrap_or_else(|| {
            "Choose a team and how much work the coordinator delegates.".into()
        }));
        menu
    }
}
