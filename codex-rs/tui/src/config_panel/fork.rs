//! [ag] Configuration rows and editors for additional preferences.
pub(crate) mod subagent;
use super::ConfigEditor;
use super::ConfigPanelStatus;
use super::ConfigSection;
use super::ConfigSetting;
use crate::app_event::AppEvent;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::popup_consts::standard_popup_hint_line;
use crate::chatwidget::ChatWidget;
use crate::local_settings::LocalSettings;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::config_toml::QuestionMode;
use codex_config::types::InlineReasoningMode;
use codex_config::types::ReasoningStatusMode;
use codex_config::types::Tui;
use codex_config::types::TuiPromptSuggestionKey;
use codex_protocol::openai_models::ModelPreset;
use codex_protocol::openai_models::ReasoningEffort;
use tokio::sync::watch;

pub(crate) const LOADING: &str = "fork-model-loading";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Questions,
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
    pub(super) fn row(self, tui: &Tui, status: &ConfigPanelStatus) -> ConfigSetting {
        let (section, description, keywords) = match self {
            Questions => (
                ConfigSection::Sessions,
                "Choose when questions open and whether Codex waits for an answer",
                "picker blocking wait shortcut",
            ),
            AgentReactions => (
                ConfigSection::Sessions,
                "Allow the agent to react to the latest message with an emoji",
                "emoji reply tui.agent_reactions",
            ),
            InlineReasoning => (
                ConfigSection::Appearance,
                "Choose when to expand reasoning summaries in full-screen chat",
                "thinking latest thought collapsed expanded inline tui.reasoning.inline",
            ),
            ReasoningStatus => (
                ConfigSection::Appearance,
                "Choose what appears above the composer during reasoning",
                "thinking preview bottom working stop interrupt hidden tui.reasoning.status",
            ),
            Suggestions => (
                ConfigSection::Input,
                "Choose whether to suggest a message, the acceptance key, and the model",
                "automatic tab space right arrow",
            ),
            ModelPicker => (
                ConfigSection::Models,
                "Set normal and Plan mode reasoning defaults for each provider",
                "default preference provider account effort",
            ),
            Subagent => (
                ConfigSection::Models,
                "Choose an account and model for subagents in every chat",
                "provider prefer default force subagent_model",
            ),
            Background => (
                ConfigSection::Models,
                "Choose the shared provider and model for suggestions and chat titles",
                "provider default",
            ),
            TitleModel => (
                ConfigSection::Models,
                "Choose a model for chat titles and /rename",
                "thread name",
            ),
            Compaction => (
                ConfigSection::Sessions,
                "Keep a percentage of recent history unchanged",
                "compact context percent tokens",
            ),
            Hooks => (
                ConfigSection::Access,
                "Choose which environment variables local prompt hooks can read",
                "terminal environment variables",
            ),
            Stash => (
                ConfigSection::Input,
                "Change the keyboard shortcut for stashing and restoring drafts",
                "stash draft composer shortcut",
            ),
            AcceptKey | SuggestionModel | Provider | SharedModel => unreachable!("child setting"),
        };
        ConfigSetting {
            section,
            label: self.label(),
            description,
            keywords,
            value: ConfigEditor::Fork(self).value(tui, status),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Questions => "Questions",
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
            Subagent => "Subagent model",
        }
    }

    pub(crate) fn path(self) -> &'static str {
        match self {
            Questions => "tools.experimental_request_user_input.mode",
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
            Subagent => "subagent_model",
            Stash | Background => unreachable!("navigation has no preference"),
        }
    }

    pub(crate) fn parent(self) -> Self {
        match self {
            AcceptKey | SuggestionModel => Suggestions,
            Provider | SharedModel => Background,
            _ => self,
        }
    }

    pub(crate) fn selection(self, tui: &Tui) -> Option<&str> {
        match self {
            Provider => tui.background.provider.as_deref(),
            SharedModel => tui.background.model.as_deref(),
            SuggestionModel => tui.suggestions.model.as_deref(),
            TitleModel => tui.chat_titles.model.as_deref(),
            _ => None,
        }
    }

    pub(super) fn value(self, tui: &Tui, status: &ConfigPanelStatus) -> String {
        match self {
            Questions => question_label(status.question_mode).into(),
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
            Subagent => subagent::label(status.subagent_mode).into(),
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
pub(crate) enum Event {
    Open(Page),
    Type(Page),
    Save(Page, Option<String>),
    Remove(String),
    PickModel(Page, String),
    PickRule(String, String),
    SaveSubagent(Option<codex_config::config_toml::SubagentModel>),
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

fn row(name: impl Into<String>, event: Event, selected: bool, dismiss: bool) -> SelectionItem {
    SelectionItem {
        name: name.into(),
        is_current: selected,
        actions: vec![Box::new(move |tx| {
            tx.send(AppEvent::ForkSetting(event.clone()))
        })],
        dismiss_on_select: dismiss,
        ..Default::default()
    }
}

fn child(page: Page, value: &str) -> SelectionItem {
    SelectionItem {
        description: Some(value.into()),
        ..row(page.label(), Event::Open(page), false, false)
    }
}

fn choice(page: Page, label: &str, key: &str, selected: bool) -> SelectionItem {
    row(label, Event::Save(page, Some(key.into())), selected, true)
}

fn view(page: Page, items: Vec<SelectionItem>) -> SelectionViewParams {
    SelectionViewParams {
        view_id: Some(page.label()),
        title: Some(page.label().into()),
        footer_hint: Some(standard_popup_hint_line()),
        initial_selected_idx: items.iter().position(|item| item.is_current),
        items,
        allow_input_when_disconnected: true,
        ..SelectionViewParams::picker()
    }
}

pub(crate) fn menu(page: Page, settings: &LocalSettings) -> SelectionViewParams {
    let tui = &settings.tui;
    let items = match page {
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
        .map(|(mode, key)| {
            choice(
                page,
                question_label(mode),
                key,
                mode == settings.question_mode,
            )
        })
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
                    percent_label(settings.keep_recent_percent)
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

pub(crate) fn catalog(
    page: Page,
    tui: &Tui,
    choices: Result<Vec<(String, String)>, String>,
) -> SelectionViewParams {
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
                items.push(SelectionItem {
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

pub(crate) fn picker_providers(
    settings: &LocalSettings,
    choices: Result<Vec<(String, String)>, String>,
) -> SelectionViewParams {
    let mut items = Vec::new();
    let mut missing = settings
        .provider_reasoning
        .model_picker
        .keys()
        .chain(settings.provider_reasoning.plan.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let notice = match choices {
        Ok(providers) => {
            for (id, name) in providers {
                missing.remove(&id);
                let mut description = match settings.provider_reasoning.model_picker.get(&id) {
                    Some(pref) => match &pref.reasoning_effort {
                        Some(effort) => format!(
                            "{} · {}",
                            pref.model,
                            ChatWidget::reasoning_effort_label(effort)
                        ),
                        None => pref.model.clone(),
                    },
                    None => "Automatic".into(),
                };
                if let Some(plan) = settings.provider_reasoning.plan.get(&id) {
                    description.push_str(&format!(
                        " · Plan {}",
                        ChatWidget::reasoning_effort_label(plan)
                    ));
                }
                items.push(SelectionItem {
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

pub(crate) fn picker_models(
    settings: &LocalSettings,
    provider: String,
    models: Result<Vec<ModelPreset>, String>,
) -> SelectionViewParams {
    let current = settings.provider_reasoning.model_picker.get(&provider);
    let mut items = vec![SelectionItem {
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
                    .filter(|level| !ChatWidget::is_advanced_reasoning_effort(level))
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
                        settings.provider_reasoning.plan.get(&provider).cloned(),
                    )
                } else {
                    Event::PickEffort {
                        provider: provider.clone(),
                        model: preset.model,
                        efforts,
                    }
                };
                items.push(SelectionItem {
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
    params.view_id = Some("fork-preferred-model");
    params.title = Some(format!("Preferred model for {provider}"));
    params.is_searchable = true;
    params.subtitle = notice;
    params
}

pub(crate) fn picker_efforts(
    settings: &LocalSettings,
    provider: String,
    model: String,
    efforts: Vec<ReasoningEffort>,
) -> SelectionViewParams {
    let current = settings
        .provider_reasoning
        .model_picker
        .get(&provider)
        .filter(|pref| pref.model == model)
        .and_then(|pref| pref.reasoning_effort.as_ref());
    let items = std::iter::once(None)
        .chain(efforts.iter().cloned().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(ChatWidget::reasoning_effort_label)
                .unwrap_or_else(|| "Use catalog default".into());
            let selected = effort.as_ref() == current;
            SelectionItem {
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
    params.view_id = Some("fork-preferred-effort");
    params.title = Some(format!("Default reasoning level for {model}"));
    params
}

pub(crate) fn picker_plan_efforts(
    settings: &LocalSettings,
    provider: String,
    preference: ModelPickerPreference,
    efforts: Vec<ReasoningEffort>,
) -> SelectionViewParams {
    let current = settings.provider_reasoning.plan.get(&provider);
    let items = std::iter::once(None)
        .chain(efforts.into_iter().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(ChatWidget::reasoning_effort_label)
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
    params.view_id = Some("fork-plan-effort");
    params.title = Some(format!("Plan mode reasoning level for {provider}"));
    params
}
