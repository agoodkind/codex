//! Build validated edits before the TUI writes local or server configuration.
use super::Page;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::types::InlineReasoningMode;
use codex_config::types::ReasoningStatusMode;
use codex_config::types::Tui;
use codex_protocol::openai_models::ReasoningEffort;

pub enum PreferenceEdit {
    Local(LocalEdit),
    Server(Option<serde_json::Value>),
}

pub struct LocalEdit {
    pub segments: Vec<String>,
    pub value: Option<toml_edit::Item>,
}

pub fn feature_edit(
    page: Page,
    target: Option<codex_config::config_toml::delegation::Target>,
) -> color_eyre::Result<LocalEdit> {
    let value = match target {
        None => toml_edit::value("chat"),
        Some(target) => {
            let model = target.model.trim();
            if model.is_empty() || model.chars().any(char::is_control) {
                color_eyre::eyre::bail!("Enter a model ID on one line.");
            }
            let mut pair = toml_edit::InlineTable::new();
            pair.insert("provider", target.provider.into());
            pair.insert("model", model.into());
            toml_edit::value(pair)
        }
    };
    Ok(LocalEdit {
        segments: page.path().split('.').map(str::to_owned).collect(),
        value: Some(value),
    })
}

pub fn model_edits(
    provider: String,
    preference: Option<ModelPickerPreference>,
    plan: Option<ReasoningEffort>,
) -> [LocalEdit; 2] {
    let plan_edit = LocalEdit {
        segments: vec![
            "plan_mode_reasoning_effort_by_provider".into(),
            provider.clone(),
        ],
        value: plan.map(|effort| toml_edit::value(effort.to_string())),
    };
    let segments = vec![Page::ModelPicker.path().into(), provider];
    let value = preference.map(|preference| {
        let mut table = toml_edit::Table::new();
        table["model"] = toml_edit::value(preference.model);
        if let Some(effort) = preference.reasoning_effort {
            table["reasoning_effort"] = toml_edit::value(effort.to_string());
        }
        toml_edit::Item::Table(table)
    });
    [LocalEdit { segments, value }, plan_edit]
}

pub fn preference_edit(
    tui: &Tui,
    page: Page,
    value: Option<&str>,
    remove: bool,
) -> color_eyre::Result<PreferenceEdit> {
    match (page, value) {
        (Page::Compaction, Some(raw)) => Ok(PreferenceEdit::Server(Some(serde_json::json!(
            percentage(raw)?
        )))),
        (Page::Compaction, None) => Ok(PreferenceEdit::Server(None)),
        (Page::Questions, Some(mode)) => Ok(PreferenceEdit::Server(Some(serde_json::json!(mode)))),
        (Page::Questions, None) => Err(color_eyre::eyre::eyre!("Select a question mode.")),
        _ => local_edit(tui, page, value, remove).map(PreferenceEdit::Local),
    }
}

pub fn percentage(raw: &str) -> color_eyre::Result<u8> {
    codex_compaction_policy::settings_percentage(raw)
        .ok_or_else(|| color_eyre::eyre::eyre!("Enter a whole percentage from 0 to 99."))
}

fn local_edit(
    tui: &Tui,
    page: Page,
    value: Option<&str>,
    remove: bool,
) -> color_eyre::Result<LocalEdit> {
    let segments = page.path().split('.').map(str::to_owned).collect();
    let Some(text) = value.map(str::trim) else {
        return Ok(LocalEdit {
            segments,
            value: None,
        });
    };
    if text.is_empty() || text.chars().any(char::is_control) {
        color_eyre::eyre::bail!("Enter a single nonempty line.");
    }
    let value =
        match page {
            Page::AgentReactions | Page::Suggestions => toml_edit::value(text.parse::<bool>()?),
            Page::InlineReasoning => {
                serde_json::from_value::<InlineReasoningMode>(serde_json::json!(text))?;
                toml_edit::value(text)
            }
            Page::ReasoningStatus => {
                serde_json::from_value::<ReasoningStatusMode>(serde_json::json!(text))?;
                toml_edit::value(text)
            }
            Page::Hooks => {
                if !text.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                }) {
                    color_eyre::eyre::bail!("Enter a variable name without a value.");
                }
                let mut names = tui.prompt_hooks.share_env.clone();
                if remove {
                    names.retain(|name| name != text);
                } else if !names.iter().any(|name| name == text) {
                    names.push(text.into());
                }
                toml_edit::value(names.into_iter().collect::<toml_edit::Array>())
            }
            _ => toml_edit::value(text),
        };
    Ok(LocalEdit {
        segments,
        value: Some(value),
    })
}
