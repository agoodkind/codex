use serde_json::Value;
use std::collections::HashMap;

pub fn has_override(
    overrides: Option<&HashMap<String, Value>>,
    model: Option<&str>,
    provider: Option<&str>,
) -> bool {
    model.is_some()
        || provider.is_some()
        || overrides.is_some_and(|values| {
            values.contains_key("model")
                || values.contains_key("model_provider")
                || values.contains_key("model_reasoning_effort")
        })
}

pub fn restore(
    overrides: &mut Option<HashMap<String, Value>>,
    model: &mut Option<String>,
    provider: &mut Option<String>,
    saved_model: Option<&str>,
    saved_provider: &str,
    saved_effort: Option<String>,
) {
    let explicit = has_override(overrides.as_ref(), model.as_deref(), provider.as_deref());

    // An explicit model or reasoning effort still inherits the saved provider.
    if provider.is_none()
        && !overrides
            .as_ref()
            .is_some_and(|values| values.contains_key("model_provider"))
    {
        *provider = Some(saved_provider.to_owned());
    }
    if explicit {
        return;
    }

    *model = saved_model.map(str::to_owned);
    if let Some(effort) = saved_effort {
        overrides
            .get_or_insert_with(HashMap::new)
            .insert("model_reasoning_effort".to_owned(), Value::String(effort));
    }
}

#[cfg(test)]
mod tests;
