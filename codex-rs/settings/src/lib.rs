//! [ag] Define fork preferences, selection state, menu choices and edit validation.
mod edit;
pub mod picker;
pub mod subagent;
#[cfg(test)]
mod tests;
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
use tokio::sync::watch;

pub enum Section {
    Appearance,
    Input,
    Models,
    Sessions,
    Access,
}

pub struct Status {
    pub question_mode: QuestionMode,
    pub keep_recent_percent: u8,
    pub pair_count: usize,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Questions,
    Startup,
    AgentReactions,
    InlineReasoning,
    ReasoningStatus,
    Suggestions,
    Background,
    TitleModel,
    Compaction,
    Hooks,
    Stash,
    AcceptKey,
    SuggestionModel,
    Provider,
    SharedModel,
    ModelPicker,
    Subagent,
}

use Page::*;

impl Page {
    pub fn requires_workspace(self) -> bool {
        matches!(
            self,
            Questions
                | Compaction
                | Subagent
                | Background
                | ModelPicker
                | TitleModel
                | SuggestionModel
                | Provider
                | SharedModel
        )
    }

    pub fn input(self) -> (&'static str, &'static str) {
        match self {
            Page::Compaction => (
                "Keep recent history",
                "Enter a whole percentage from 0 to 99",
            ),
            Page::Hooks => (
                "Add an environment variable",
                "Enter a variable name, such as REX_BLOCK",
            ),
            _ => (self.label(), "Enter a model ID"),
        }
    }

    pub fn metadata(self) -> (Section, &'static str, &'static str) {
        match self {
            Questions => (
                Section::Sessions,
                "Choose when questions open and whether Codex waits for an answer",
                "picker blocking wait shortcut",
            ),
            Startup => (
                Section::Sessions,
                "Choose the starting mode for new chats",
                "preferred startup mode plan default delegation",
            ),
            AgentReactions => (
                Section::Sessions,
                "Allow the agent to react to the latest message with an emoji",
                "emoji reply tui.agent_reactions",
            ),
            InlineReasoning => (
                Section::Appearance,
                "Choose when to expand reasoning summaries in full-screen chat",
                "thinking latest thought collapsed expanded inline tui.reasoning.inline",
            ),
            ReasoningStatus => (
                Section::Appearance,
                "Choose what appears above the composer during reasoning",
                "thinking preview bottom working stop interrupt hidden tui.reasoning.status",
            ),
            Suggestions => (
                Section::Input,
                "Choose whether to suggest a message, the acceptance key, and the model",
                "automatic tab space right arrow",
            ),
            ModelPicker => (
                Section::Models,
                "Set normal and Plan mode reasoning defaults for each provider",
                "default preference provider account effort",
            ),
            Subagent => (
                Section::Models,
                "Choose model pairs and coordinator access",
                "provider subagent delegation model pairs",
            ),
            Background => (
                Section::Models,
                "Choose the shared provider and model for suggestions and chat titles",
                "provider default",
            ),
            TitleModel => (
                Section::Models,
                "Choose a model for chat titles and /rename",
                "thread name",
            ),
            Compaction => (
                Section::Sessions,
                "Keep a percentage of recent history unchanged",
                "compact context percent tokens",
            ),
            Hooks => (
                Section::Access,
                "Choose which environment variables local prompt hooks can read",
                "terminal environment variables",
            ),
            Stash => (
                Section::Input,
                "Change the keyboard shortcut for stashing and restoring drafts",
                "stash draft composer shortcut",
            ),
            AcceptKey | SuggestionModel | Provider | SharedModel => unreachable!("child setting"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Questions => "Questions",
            Startup => "Startup mode",
            AgentReactions => "Agent reactions",
            InlineReasoning => "Inline reasoning",
            ReasoningStatus => "Reasoning status",
            Suggestions => "Prompt suggestions",
            Background => "Background models",
            TitleModel => "Chat title model",
            Compaction => "Compaction",
            Hooks => "Prompt hooks",
            Stash => "Stash draft",
            AcceptKey => "Accept with",
            SuggestionModel => "Suggestion model",
            Provider => "Provider",
            SharedModel => "Shared model",
            ModelPicker => "Model preferences",
            Subagent => "Delegation",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Questions => "tools.experimental_request_user_input.mode",
            Startup => "tui.startup_mode",
            AgentReactions => "tui.agent_reactions",
            InlineReasoning => "tui.reasoning.inline",
            ReasoningStatus => "tui.reasoning.status",
            Suggestions => "tui.suggestions.automatic",
            AcceptKey => "tui.suggestions.accept_key",
            SuggestionModel => "tui.suggestions.model",
            Provider => "tui.background.provider",
            SharedModel => "tui.background.model",
            TitleModel => "tui.chat_titles.model",
            Compaction => "compaction.keep_recent_percent",
            Hooks => "tui.prompt_hooks.share_env",
            ModelPicker => "model_picker",
            Subagent => "delegation",
            Stash | Background => unreachable!("navigation has no preference"),
        }
    }

    pub fn parent(self) -> Self {
        match self {
            AcceptKey | SuggestionModel => Suggestions,
            Provider | SharedModel => Background,
            _ => self,
        }
    }

    pub fn selection(self, tui: &Tui) -> Option<&str> {
        match self {
            Provider => tui.background.provider.as_deref(),
            SharedModel => tui.background.model.as_deref(),
            SuggestionModel => tui.suggestions.model.as_deref(),
            TitleModel => tui.chat_titles.model.as_deref(),
            _ => None,
        }
    }

    pub fn display_value(self, tui: &Tui, status: Status) -> String {
        match self {
            Questions => question_label(status.question_mode).into(),
            Startup => tui.startup_mode.label().into(),
            AgentReactions => if tui.agent_reactions { "On" } else { "Off" }.into(),
            InlineReasoning => inline_label(tui.reasoning.inline).into(),
            ReasoningStatus => status_label(tui.reasoning.status).into(),
            Suggestions => if tui.prompt_suggestions_enabled() {
                "On"
            } else {
                "Off"
            }
            .into(),
            Background => tui
                .background
                .provider
                .as_deref()
                .unwrap_or("Use chat provider")
                .into(),
            TitleModel => tui.title_model().unwrap_or("Automatic").into(),
            Compaction => percent_label(status.keep_recent_percent),
            Hooks => format!("{} selected", tui.prompt_hooks.share_env.len()),
            Stash => "Edit shortcut".into(),
            ModelPicker => "By provider".into(),
            Subagent => format!("{} pairs", status.pair_count),
            _ => unreachable!("child setting"),
        }
    }
}

fn inline_label(mode: InlineReasoningMode) -> &'static str {
    match mode {
        InlineReasoningMode::Collapsed => "Collapsed by default",
        InlineReasoningMode::CollapseOnCompletion => "Expanded by default, collapse on completion",
        InlineReasoningMode::LatestExpanded => "Latest thought expanded",
        InlineReasoningMode::Expanded => "Expanded by default",
        InlineReasoningMode::AlwaysExpanded => "Always expanded",
    }
}

fn status_label(mode: ReasoningStatusMode) -> &'static str {
    match mode {
        ReasoningStatusMode::Preview => "Live preview",
        ReasoningStatusMode::Working => "Working",
        ReasoningStatusMode::Hint => "Stop hint only",
        ReasoningStatusMode::Hidden => "Hidden",
    }
}

fn percent_label(percent: u8) -> String {
    if percent == 0 {
        "Ordinary".into()
    } else {
        format!("Keep {percent}%")
    }
}

fn question_label(mode: QuestionMode) -> &'static str {
    match mode {
        QuestionMode::Wait => "Open and wait",
        QuestionMode::Open => "Open and keep working",
        QuestionMode::Shortcut => "Show shortcut and keep working",
    }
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

pub fn catalog(page: Page, tui: &Tui, choices: Result<Vec<(String, String)>, String>) -> Menu {
    let current = page.selection(tui);
    let default = match page {
        Provider => "Use chat provider".to_owned(),
        SuggestionModel | TitleModel if tui.background.model.is_some() => format!(
            "Use shared model ({})",
            tui.background.model.as_deref().unwrap_or_default()
        ),
        SuggestionModel => "Use chat model".to_owned(),
        _ => "Automatic".to_owned(),
    };
    let mut items = vec![row(
        default,
        Event::Save(page, None),
        current.is_none(),
        true,
    )];
    let notice = match choices {
        Ok(choices) => {
            for (id, label) in choices {
                items.push(Choice {
                    description: (label != id).then(|| id.clone()),
                    search_value: Some(format!("{label} {id}")),
                    ..choice(page, &label, &id, Some(id.as_str()) == current)
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    if page != Provider {
        items.push(row("Enter a model ID", Event::Type(page), false, true));
    }
    let mut params = view(page, items);
    params.is_searchable = true;
    params.subtitle = notice;
    params
}

pub fn picker_providers(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    choices: Result<Vec<(String, String)>, String>,
) -> Menu {
    let mut items = Vec::new();
    let mut missing = reasoning
        .model_picker
        .keys()
        .chain(reasoning.plan.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let notice = match choices {
        Ok(providers) => {
            for (id, name) in providers {
                missing.remove(&id);
                let mut description = match reasoning.model_picker.get(&id) {
                    Some(pref) => match &pref.reasoning_effort {
                        Some(effort) => format!("{} · {}", pref.model, effort_label(effort)),
                        None => pref.model.clone(),
                    },
                    None => "Automatic".into(),
                };
                if let Some(plan) = reasoning.plan.get(&id) {
                    description.push_str(&format!(" · Plan {}", effort_label(plan)));
                }
                items.push(Choice {
                    description: Some(description),
                    dismiss_parent_on_child_accept: true,
                    ..row(
                        format!("{name} ({id})"),
                        Event::PickModel(ModelPicker, id),
                        false,
                        false,
                    )
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    for id in missing {
        items.push(row(
            format!("Clear preference for {id}"),
            Event::SaveModel(id.clone(), None, None),
            false,
            true,
        ));
    }
    let mut params = view(ModelPicker, items);
    params.subtitle = notice.or_else(|| {
        Some("Choose a model, then set the reasoning levels for normal chats and Plan mode.".into())
    });
    params
}

pub fn picker_models(
    reasoning: &ProviderReasoning,
    is_advanced: fn(&ReasoningEffort) -> bool,
    provider: String,
    models: Result<Vec<ModelPreset>, String>,
) -> Menu {
    let current = reasoning.model_picker.get(&provider);
    let mut items = vec![Choice {
        search_value: Some("Automatic".into()),
        ..row(
            "Automatic",
            Event::SaveModel(provider.clone(), None, None),
            current.is_none(),
            true,
        )
    }];
    let notice = match models {
        Ok(models) => {
            for preset in models.into_iter().filter(|model| model.show_in_picker) {
                let selected = current.is_some_and(|pref| pref.model == preset.model);
                let search_value = Some(format!("{} {}", preset.display_name, preset.model));
                let efforts = preset
                    .supported_reasoning_efforts
                    .into_iter()
                    .map(|level| level.effort)
                    .filter(|level| !is_advanced(level))
                    .collect::<Vec<_>>();
                let direct = efforts.is_empty();
                let description =
                    (preset.display_name != preset.model).then(|| preset.model.clone());
                let event = if direct {
                    Event::SaveModel(
                        provider.clone(),
                        Some(ModelPickerPreference {
                            model: preset.model,
                            reasoning_effort: None,
                        }),
                        reasoning.plan.get(&provider).cloned(),
                    )
                } else {
                    Event::PickEffort {
                        provider: provider.clone(),
                        model: preset.model,
                        efforts,
                    }
                };
                items.push(Choice {
                    description,
                    search_value,
                    dismiss_parent_on_child_accept: !direct,
                    ..row(preset.display_name, event, selected, direct)
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-preferred-model";
    params.title = format!("Preferred model for {provider}");
    params.is_searchable = true;
    params.subtitle = notice;
    params
}

pub fn picker_efforts(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    provider: String,
    model: String,
    efforts: Vec<ReasoningEffort>,
) -> Menu {
    let current = reasoning
        .model_picker
        .get(&provider)
        .filter(|pref| pref.model == model)
        .and_then(|pref| pref.reasoning_effort.as_ref());
    let items = std::iter::once(None)
        .chain(efforts.iter().cloned().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(effort_label)
                .unwrap_or_else(|| "Use catalog default".into());
            let selected = effort.as_ref() == current;
            Choice {
                dismiss_parent_on_child_accept: true,
                ..row(
                    label,
                    Event::PickPlanEffort {
                        provider: provider.clone(),
                        preference: ModelPickerPreference {
                            model: model.clone(),
                            reasoning_effort: effort,
                        },
                        efforts: efforts.clone(),
                    },
                    selected,
                    false,
                )
            }
        })
        .collect();
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-preferred-effort";
    params.title = format!("Default reasoning level for {model}");
    params
}

pub fn picker_plan_efforts(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    provider: String,
    preference: ModelPickerPreference,
    efforts: Vec<ReasoningEffort>,
) -> Menu {
    let current = reasoning.plan.get(&provider);
    let items = std::iter::once(None)
        .chain(efforts.into_iter().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(effort_label)
                .unwrap_or_else(|| "Use global Plan mode default".into());
            let selected = effort.as_ref() == current;
            row(
                label,
                Event::SaveModel(provider.clone(), Some(preference.clone()), effort),
                selected,
                true,
            )
        })
        .collect();
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-plan-effort";
    params.title = format!("Plan mode reasoning level for {provider}");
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
