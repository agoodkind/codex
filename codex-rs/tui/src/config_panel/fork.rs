//! [ag] The Fork tab and its child editors share one catalog of preferences.
use super::ConfigEditor;
use super::ConfigPanelStatus;
use super::ConfigSection;
use super::ConfigSetting;
use crate::app_event::AppEvent;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::popup_consts::standard_popup_hint_line;
use crate::local_settings::LocalSettings;
use codex_config::config_toml::QuestionMode;
use codex_config::types::Tui;
use codex_config::types::TuiPromptSuggestionKey;
use tokio::sync::watch;

pub(crate) const LOADING: &str = "fork-model-loading";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Questions,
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
}

use Page::*;

const TAB: &[(Page, &str, &str)] = &[
    (
        Questions,
        "Choose when questions open and whether Codex waits for an answer",
        "picker blocking wait shortcut",
    ),
    (
        Suggestions,
        "Choose whether to suggest a message, the acceptance key, and the model",
        "automatic tab space right arrow",
    ),
    (
        Background,
        "Choose the shared provider and model for suggestions and chat titles",
        "provider default",
    ),
    (
        TitleModel,
        "Choose a model for chat titles and /rename",
        "thread name",
    ),
    (
        Compaction,
        "Keep a percentage of recent history unchanged",
        "compact context percent tokens",
    ),
    (
        Hooks,
        "Choose which environment variables local prompt hooks can read",
        "terminal environment variables",
    ),
    (
        Stash,
        "Change the keyboard shortcut for stashing and restoring drafts",
        "stash draft composer shortcut",
    ),
];

pub(super) fn rows(tui: &Tui, status: ConfigPanelStatus) -> Vec<ConfigSetting> {
    let mut rows: Vec<_> = TAB
        .iter()
        .map(|&(page, description, keywords)| ConfigSetting {
            section: ConfigSection::Fork,
            label: page.label(),
            description,
            keywords,
            value: ConfigEditor::Fork(page).value(tui, status),
        })
        .collect();
    rows.push(ConfigSetting {
        section: ConfigSection::Fork,
        label: "Provider models",
        description: "Edit provider accounts, model discovery, and model IDs",
        keywords: "gateway catalog model provider group",
        value: ConfigEditor::ModelProviders.value(tui, status),
    });
    rows
}

impl Page {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Questions => "Questions",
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
        }
    }

    pub(crate) fn path(self) -> &'static str {
        match self {
            Questions => "tools.experimental_request_user_input.mode",
            Suggestions => "tui.suggestions.automatic",
            AcceptKey => "tui.suggestions.accept_key",
            SuggestionModel => "tui.suggestions.model",
            Provider => "tui.background.provider",
            SharedModel => "tui.background.model",
            TitleModel => "tui.chat_titles.model",
            Compaction => "compaction.keep_recent_percent",
            Hooks => "tui.prompt_hooks.share_env",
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

    pub(super) fn value(self, tui: &Tui, status: ConfigPanelStatus) -> String {
        match self {
            Questions => question_label(status.question_mode).into(),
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
            _ => unreachable!("child setting"),
        }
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
