//! [ag] Define fork preferences, selection state, menu choices and edit validation.
mod catalog;
mod edit;
mod pages;
mod picker_menu;
use Page::*;
use pages::inline_label;
use pages::percent_label;
use pages::question_label;
use pages::status_label;
pub mod picker;
pub mod provider;
pub mod subagent;
#[cfg(test)]
mod tests;
pub use catalog::catalog;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::config_toml::ProviderReasoning;
use codex_config::config_toml::QuestionMode;
use codex_config::types::InlineReasoningMode;
use codex_config::types::ReasoningStatusMode;
use codex_config::types::Tui;
use codex_config::types::TuiPromptSuggestionKey;
use codex_protocol::openai_models::ModelPreset;
use codex_protocol::openai_models::ReasoningEffort;
pub use edit::LocalEdit;
pub use edit::PreferenceEdit;
pub use edit::model_edits;
pub use edit::percentage;
pub use edit::preference_edit;
pub use pages::Page;
pub use pages::Section;
pub use pages::Status;
pub use picker_menu::picker_efforts;
pub use picker_menu::picker_models;
pub use picker_menu::picker_plan_efforts;
pub use picker_menu::picker_providers;
use tokio::sync::watch;

pub struct Choice {
    pub name: String,
    pub description: Option<String>,
    pub search_value: Option<String>,
    pub event: Event,
    pub is_current: bool,
    pub dismiss_on_select: bool,
    pub dismiss_parent_on_child_accept: bool,
}

pub struct Menu {
    pub view_id: &'static str,
    pub title: String,
    pub subtitle: Option<String>,
    pub initial_selected_idx: Option<usize>,
    pub items: Vec<Choice>,
    pub is_searchable: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    Open(Page),
    Type(Page),
    Save(Page, Option<String>),
    Remove(String),
    PickModel(Page, String),
    Delegation(Box<subagent::Action>),
    Models {
        page: Page,
        provider: String,
        dismissed: watch::Receiver<()>,
        models: Result<Vec<ModelPreset>, String>,
    },
    PickEffort {
        provider: String,
        model: String,
        efforts: Vec<ReasoningEffort>,
    },
    PickPlanEffort {
        provider: String,
        preference: ModelPickerPreference,
        efforts: Vec<ReasoningEffort>,
    },
    SaveModel(
        String,
        Option<ModelPickerPreference>,
        Option<ReasoningEffort>,
    ),
    Catalog {
        page: Page,
        dismissed: watch::Receiver<()>,
        choices: Result<Vec<(String, String)>, String>,
    },
}

fn row(name: impl Into<String>, event: Event, selected: bool, dismiss: bool) -> Choice {
    Choice {
        name: name.into(),
        description: None,
        search_value: None,
        event,
        is_current: selected,
        dismiss_on_select: dismiss,
        dismiss_parent_on_child_accept: false,
    }
}

fn child(page: Page, value: &str) -> Choice {
    Choice {
        description: Some(value.into()),
        ..row(page.label(), Event::Open(page), false, false)
    }
}

fn choice(page: Page, label: &str, key: &str, selected: bool) -> Choice {
    row(label, Event::Save(page, Some(key.into())), selected, true)
}

fn view(page: Page, items: Vec<Choice>) -> Menu {
    Menu {
        view_id: page.label(),
        title: page.label().into(),
        subtitle: None,
        initial_selected_idx: items.iter().position(|item| item.is_current),
        items,
        is_searchable: false,
    }
}

pub fn menu(page: Page, tui: &Tui, question_mode: QuestionMode, keep_recent_percent: u8) -> Menu {
    let items = match page {
        Startup => {
            use codex_config::config_toml::delegation::StartupMode;
            [
                StartupMode::Default,
                StartupMode::Plan,
                StartupMode::Delegation,
            ]
            .into_iter()
            .map(|mode| {
                choice(
                    page,
                    mode.label(),
                    &mode.label().to_ascii_lowercase(),
                    mode == tui.startup_mode,
                )
            })
            .collect()
        }
        AgentReactions => vec![
            choice(page, "On", "true", tui.agent_reactions),
            choice(page, "Off", "false", !tui.agent_reactions),
        ],
        InlineReasoning => [
            (InlineReasoningMode::Collapsed, "collapsed"),
            (
                InlineReasoningMode::CollapseOnCompletion,
                "collapse_on_completion",
            ),
            (InlineReasoningMode::LatestExpanded, "latest_expanded"),
            (InlineReasoningMode::Expanded, "expanded"),
            (InlineReasoningMode::AlwaysExpanded, "always_expanded"),
        ]
        .into_iter()
        .map(|(mode, key)| choice(page, inline_label(mode), key, mode == tui.reasoning.inline))
        .collect(),
        ReasoningStatus => [
            (ReasoningStatusMode::Preview, "preview"),
            (ReasoningStatusMode::Working, "working"),
            (ReasoningStatusMode::Hint, "hint"),
            (ReasoningStatusMode::Hidden, "hidden"),
        ]
        .into_iter()
        .map(|(mode, key)| choice(page, status_label(mode), key, mode == tui.reasoning.status))
        .collect(),
        Questions => [
            (QuestionMode::Wait, "wait"),
            (QuestionMode::Open, "open"),
            (QuestionMode::Shortcut, "shortcut"),
        ]
        .into_iter()
        .map(|(mode, key)| choice(page, question_label(mode), key, mode == question_mode))
        .collect(),
        Suggestions => {
            let on = tui.prompt_suggestions_enabled();
            vec![
                row(
                    if on {
                        "Automatic suggestions: On"
                    } else {
                        "Automatic suggestions: Off"
                    },
                    Event::Save(page, Some((!on).to_string())),
                    false,
                    false,
                ),
                child(
                    AcceptKey,
                    match tui.suggestions.accept_key {
                        TuiPromptSuggestionKey::Auto => "Auto",
                        TuiPromptSuggestionKey::Tab => "Tab",
                        TuiPromptSuggestionKey::Space => "Space",
                        TuiPromptSuggestionKey::Right => "Right Arrow",
                    },
                ),
                child(
                    SuggestionModel,
                    tui.suggestion_model().unwrap_or("Use chat model"),
                ),
            ]
        }
        AcceptKey => [
            (TuiPromptSuggestionKey::Auto, "Auto", "auto"),
            (TuiPromptSuggestionKey::Tab, "Tab", "tab"),
            (TuiPromptSuggestionKey::Space, "Space", "space"),
            (TuiPromptSuggestionKey::Right, "Right Arrow", "right"),
        ]
        .into_iter()
        .map(|(key, label, id)| choice(page, label, id, tui.suggestions.accept_key == key))
        .collect(),
        Background => vec![
            child(
                Provider,
                tui.background
                    .provider
                    .as_deref()
                    .unwrap_or("Use chat provider"),
            ),
            child(
                SharedModel,
                tui.background.model.as_deref().unwrap_or("Automatic"),
            ),
        ],
        Compaction => vec![
            row(
                format!(
                    "Keep recent history · {}",
                    percent_label(keep_recent_percent)
                ),
                Event::Type(page),
                false,
                false,
            ),
            row(
                "Use ordinary compaction",
                Event::Save(page, None),
                false,
                false,
            ),
        ],
        Hooks => {
            let mut items = vec![row("Add variable", Event::Type(page), false, false)];
            items.extend(tui.prompt_hooks.share_env.iter().map(|name| {
                row(
                    format!("Remove {name}"),
                    Event::Remove(name.clone()),
                    false,
                    false,
                )
            }));
            items
        }
        _ => unreachable!("catalogs and shortcuts use their own editors"),
    };
    let mut params = view(page, items);
    params.subtitle = match page {
        AgentReactions => Some("Turning reactions off keeps past reactions and the emoji picker."),
        InlineReasoning => {
            Some("Select a heading to toggle its summary. Always expanded removes the toggle.")
        }
        ReasoningStatus => Some("The interrupt shortcut still works when Codex hides the row."),
        Questions => Some("Unanswered questions stay available until answered or skipped."),
        Compaction => {
            Some("Choose a percentage from 0 to 99. Codex keeps whole messages and tool exchanges.")
        }
        Hooks => Some("Share only nonsecret variable names with local prompt hooks."),
        Background => Some("The chosen provider receives chat context for suggestions and titles."),
        AcceptKey => Some("Auto uses Tab and also accepts Space on Rex mobile."),
        _ => None,
    }
    .map(str::to_string);
    params
}

/// A selection is valid only for the chat and provider catalog that opened the picker.
pub struct PickerScope<Backend, Thread, Revision> {
    pub backend: Backend,
    pub thread: Option<Thread>,
    pub provider_revision: Revision,
}

impl<Backend: Eq, Thread: Eq, Revision: Eq> PickerScope<Backend, Thread, Revision> {
    pub fn accepts(
        &self,
        backend: Backend,
        thread: Option<Thread>,
        provider_may_have_changed: bool,
        provider_revision: Revision,
    ) -> bool {
        self.backend == backend
            && self.thread == thread
            && !provider_may_have_changed
            && self.provider_revision == provider_revision
    }
}

pub fn coordination_is_current(
    thread: codex_protocol::ThreadId,
    current: Option<codex_protocol::ThreadId>,
) -> bool {
    current == Some(thread)
}

pub enum ViewPreference {
    Reactions,
    Reasoning,
    Backend,
    Skip,
}

impl Page {
    pub fn view_preference<Backend: Eq>(
        self,
        view_owner: Option<Backend>,
        settings_owner: Backend,
    ) -> ViewPreference {
        match self {
            Self::AgentReactions => ViewPreference::Reactions,
            Self::InlineReasoning | Self::ReasoningStatus => ViewPreference::Reasoning,
            _ if view_owner.is_some_and(|owner| owner != settings_owner) => ViewPreference::Skip,
            _ => ViewPreference::Backend,
        }
    }
}

pub fn discovery_view_is_present(dismissed: &tokio::sync::watch::Receiver<()>) -> bool {
    matches!(dismissed.has_changed(), Ok(false))
}

pub fn cycle_mode<Mode>(
    current: Mode,
    presses: usize,
    mut next: impl FnMut(Mode) -> Option<Mode>,
) -> Option<Mode> {
    (0..presses).try_fold(current, |mode, _| next(mode))
}
