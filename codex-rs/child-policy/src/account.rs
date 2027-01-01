//! [ag] Resolve a child model before core checks the selected account.

#[cfg(test)]
mod tests;

pub enum Preference<'a> {
    Prefer,
    Default { provider: &'a str, model: &'a str },
    Force { provider: &'a str, model: &'a str },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Selection<'provider, 'model> {
    pub provider: Option<&'provider str>,
    pub model: Option<&'model str>,
}

/// A model alone uses the current account. A provider switch requires an explicit model.
pub fn select<'provider, 'model: 'provider>(
    preference: Option<Preference<'model>>,
    provider: Option<&'provider str>,
    model: Option<&'model str>,
) -> Result<Selection<'provider, 'model>, String> {
    let (provider, model) = match (preference, provider, model) {
        (Some(Preference::Force { provider, model }), _, _)
        | (Some(Preference::Default { provider, model }), None, None) => {
            (Some(provider), Some(model))
        }
        _ => (provider, model),
    };
    if let Some(id) = provider
        && (id.trim().is_empty() || model.is_none_or(|name| name.trim().is_empty()))
    {
        return Err("Specify both model_provider and model for the subagent.".to_owned());
    }
    Ok(Selection { provider, model })
}

/// Restore effort only with its model. A saved model without effort clears inherited effort.
pub fn resumed_model<E>(model: Option<String>, effort: Option<E>) -> Option<(String, Option<E>)> {
    model.map(|model| (model, effort))
}

pub fn provider_eligible(
    allowed: bool,
    current: bool,
    builtin_account: bool,
    has_api_key: impl FnOnce() -> bool,
) -> bool {
    allowed && (current || builtin_account || has_api_key())
}

pub fn reuses_catalog(child_provider: &str, parent_provider: &str) -> bool {
    child_provider == parent_provider
}
