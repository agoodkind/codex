//! [ag] Interpret provider edits before the terminal writes configuration.

pub fn optional_field(value: Option<&String>) -> Option<Option<String>> {
    value.map(|value| (!value.is_empty()).then(|| value.clone()))
}

pub fn discovery(value: Option<&str>) -> Result<Option<bool>, &'static str> {
    match value {
        Some("On") => Ok(Some(true)),
        Some("Off") => Ok(Some(false)),
        Some(_) => Err("Select On or Off for model discovery."),
        None => Ok(None),
    }
}

pub fn model_ids(value: Option<&str>) -> Option<Vec<String>> {
    value.map(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect()
    })
}

pub fn validate_variable(key: &str, url: &str) -> Result<(), &'static str> {
    if key.is_empty() {
        return Ok(());
    }
    if url.trim().is_empty() {
        return Err("Enter a base URL to use this API key variable.");
    }
    if !(key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    {
        return Err("Enter an environment variable name such as TEAM_API_KEY.");
    }
    Ok(())
}

pub struct GatewayEdit {
    pub endpoint_changed: bool,
    pub key_changed: bool,
    pub display_rename: bool,
}

pub fn affected_catalog<'a>(provider: &'a str, gateway: Option<GatewayEdit>) -> Option<&'a str> {
    if gateway
        .is_some_and(|edit| !edit.endpoint_changed && !edit.key_changed && edit.display_rename)
    {
        return None;
    }
    Some(provider)
}

pub fn includes_catalog(edited: &str, catalog: Option<&str>) -> bool {
    catalog.is_none_or(|provider| provider == edited)
}

pub fn select_catalog(
    cloud: bool,
    catalog: Option<&str>,
    configured: &str,
    current: impl FnOnce() -> bool,
) -> bool {
    !cloud && catalog.is_some_and(|provider| provider != configured || !current())
}

#[cfg(test)]
mod tests;

pub struct ActiveSwitch<'a> {
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a codex_protocol::openai_models::ReasoningEffort>,
    pub tier: Option<Option<&'a str>>,
    pub permissions: bool,
    pub approval_policy: bool,
    pub approvals_reviewer: bool,
}

impl ActiveSwitch<'_> {
    pub fn changes_reply(
        &self,
        model: &str,
        effort: Option<&codex_protocol::openai_models::ReasoningEffort>,
        tier: Option<&str>,
    ) -> Result<bool, &'static str> {
        if self.permissions || self.approval_policy || self.approvals_reviewer {
            return Err(
                "This model requires a permission change. Select it after the turn finishes.",
            );
        }
        Ok(self.provider.is_some()
            || self.model.is_some_and(|next| next != model)
            || self.effort.is_some_and(|next| Some(next) != effort)
            || self.tier.is_some_and(|next| next != tier))
    }
}

pub fn validate_model(
    models: &[codex_protocol::openai_models::ModelPreset],
    model: &str,
) -> Result<(), &'static str> {
    if models
        .iter()
        .any(|preset| preset.show_in_picker && preset.model == model)
    {
        Ok(())
    } else {
        Err("The model list changed. Reopen /model.")
    }
}
