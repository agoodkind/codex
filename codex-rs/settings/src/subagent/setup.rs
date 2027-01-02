//! [ag] Keep interview answers separate from the saved team and global preferences.

use super::recommendation::Answers;
use super::recommendation::ModelChoice;
use super::recommendation::Recommendation;
use super::*;

#[cfg(test)]
mod tests;

pub const WAITING: &str = "team-setup-loading";

#[derive(Debug, Default)]
pub struct Catalog {
    pub models: Vec<ModelChoice>,
    pub unavailable: Vec<String>,
}

impl Catalog {
    pub fn team_labels(&self) -> TeamLabels {
        let mut labels = TeamLabels::default();
        for choice in &self.models {
            labels
                .providers
                .insert(choice.provider.clone(), choice.provider_name.clone());
            if !choice.model.display_name.trim().is_empty() {
                labels
                    .models
                    .entry(choice.provider.clone())
                    .or_default()
                    .insert(
                        choice.model.model.clone(),
                        choice.model.display_name.clone(),
                    );
            }
        }
        labels
    }
}

#[derive(Clone, Debug)]
pub enum Step {
    Start(String),
    Previous,
    Answer(Question, String),
    Custom(Option<Question>),
    Revise(String),
    Review,
    Retry,
    Cancel,
}

#[derive(Clone, Copy, Debug)]
pub enum Question {
    Work,
    Priority,
    Coordination,
    Providers,
}

impl Question {
    pub fn title(self) -> &'static str {
        match self {
            Self::Work => "What kind of work will this team do most often?",
            Self::Priority => "What matters most for this work?",
            Self::Coordination => "How much work should the coordinator do?",
            Self::Providers => "Which models should the team use?",
        }
    }

    fn answer(self, answers: &mut Answers) -> &mut Option<String> {
        match self {
            Self::Work => &mut answers.work,
            Self::Priority => &mut answers.priority,
            Self::Coordination => &mut answers.coordination,
            Self::Providers => &mut answers.providers,
        }
    }
}

#[derive(Default)]
pub struct Interview {
    pub answers: Answers,
    history: Vec<Question>,
}

impl Interview {
    pub fn next_question(&self) -> Option<Question> {
        let answers = &self.answers;
        if answers.work.is_none() {
            Some(Question::Work)
        } else if answers.priority.is_none() {
            Some(Question::Priority)
        } else if answers.coordination.is_none() {
            Some(Question::Coordination)
        } else if answers.providers.is_none() {
            Some(Question::Providers)
        } else {
            None
        }
    }

    pub fn answer(&mut self, question: Question, answer: String) {
        *question.answer(&mut self.answers) = Some(answer);
        self.history.push(question);
    }

    pub fn previous(&mut self) -> Option<Question> {
        let question = self.history.pop()?;
        *question.answer(&mut self.answers) = None;
        Some(question)
    }

    pub fn question(&self, question: Question, catalog: &Catalog) -> Menu {
        let mut choices = Vec::new();
        let mut add = |label: &str, description: &str| {
            choices.push(choice(
                label,
                description,
                Step::Answer(question, label.to_owned()),
            ));
        };
        match question {
            Question::Work => {
                add("Software Development", "Build features and fix bugs.");
                add("Code Review", "Find problems and suggest improvements.");
                add("Research", "Gather and compare information.");
                add("General Purpose", "Handle a variety of tasks.");
            }
            Question::Priority => {
                add("Balanced", "Balance speed, cost and thoroughness.");
                add("Speed", "Finish routine tasks quickly.");
                add("Quality", "Spend more time checking the work.");
                add("Cost", "Favor less expensive models.");
            }
            Question::Coordination => {
                add("Delegate Everything", "Assign all work to subagents.");
                add(
                    CoordinationLevel::Review.label(),
                    "Check completed work and request corrections.",
                );
                add("Help with the Work", "Handle smaller tasks directly.");
                add(
                    CoordinationLevel::Share.label(),
                    "Split the work evenly with subagents.",
                );
            }
            Question::Providers => {
                add("Recommend Models", "Choose from all available providers.");
                for provider in catalog
                    .models
                    .iter()
                    .map(|choice| &choice.provider_name)
                    .collect::<std::collections::BTreeSet<_>>()
                {
                    add(provider, &format!("Use only models from {provider}."));
                }
            }
        }
        choices.push(custom(Some(question)));
        let mut view = menu(
            "team-setup-question",
            question.title(),
            choices,
            0,
            Action::Setup(Step::Previous),
        );
        if self.history.is_empty() {
            view.subtitle = Some("Codex will use these answers to suggest a team. Review or change the team before saving.".into());
            view.items.last_mut().expect("Back button").name = "Cancel".into();
        }
        if matches!(question, Question::Providers) && !catalog.unavailable.is_empty() {
            view.note = Some(format!(
                "Codex could not load models for {}.",
                catalog.unavailable.join(", ")
            ));
        }
        view
    }
}

fn choice(name: &str, description: &str, step: Step) -> Choice {
    describe(item(name, Action::Setup(step)), description)
}

fn custom(question: Option<Question>) -> Choice {
    let (name, description) = match question {
        None => ("Make Changes", "Tell Codex what to adjust."),
        Some(Question::Providers) => ("Custom", "Include or exclude specific models or providers."),
        Some(_) => ("Something Else", "Answer in your own words."),
    };
    Choice {
        dismiss_on_select: false,
        dismiss_parent_on_child_accept: true,
        ..choice(name, description, Step::Custom(question))
    }
}

pub fn review(recommendation: &Recommendation, team_count: usize, labels: &TeamLabels) -> Menu {
    let draft = Draft {
        team: recommendation.team.clone(),
        original: None,
        list: TeamList::Guided(recommendation.level),
        list_index: team_count,
    };
    let mut view = menu(
        "team-setup-review",
        "How does this team look?",
        vec![
            describe(
                item("Review Team", Action::Edit(draft, 0)),
                "Review and edit the proposed team.",
            ),
            custom(None),
            choice(
                "Start Over",
                "Answer the questions again.",
                Step::Start(String::new()),
            ),
        ],
        0,
        Action::Setup(Step::Cancel),
    );
    view.items.last_mut().expect("Back button").name = "Cancel".into();
    describe_back(&mut view, "Leave without saving.");
    view.subtitle = Some(format!(
        "{}\n{}\nRecommended delegation level: {}",
        team_title(&recommendation.team, labels),
        recommendation.explanation,
        recommendation.level.label()
    ));
    view
}

pub fn waiting(message: &str) -> Menu {
    let mut view = menu(WAITING, message, vec![], 0, Action::Setup(Step::Previous));
    view.items.last_mut().expect("Back button").name = "Cancel".into();
    view
}

pub fn failed(message: String) -> Menu {
    let mut view = menu(
        "team-setup-error",
        "Codex Could Not Finish Setup",
        vec![
            choice("Try Again", "Keep the answers and retry.", Step::Retry),
            choice(
                "Start Over",
                "Answer the questions again.",
                Step::Start(String::new()),
            ),
            choice("Cancel", "Leave without saving.", Step::Cancel),
        ],
        0,
        Action::Setup(Step::Previous),
    );
    view.subtitle = Some(message);
    view
}
