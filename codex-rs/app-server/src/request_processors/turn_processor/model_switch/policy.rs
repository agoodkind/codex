use crate::error_code::invalid_request;
use codex_app_server_protocol::JSONRPCErrorError;

pub(super) fn validate_selection(
    model: Option<&str>,
    effort_supplied: bool,
    tier_supplied: bool,
) -> Result<(), JSONRPCErrorError> {
    if model.is_none() && !effort_supplied && !tier_supplied {
        return Err(invalid_request(
            "Select a model, reasoning effort, or speed.",
        ));
    }
    if model.is_some_and(|name| name.trim().is_empty()) {
        return Err(invalid_request("Select a model with a nonempty name."));
    }
    Ok(())
}

pub(super) fn provider_model(model: Option<&str>) -> Result<&str, JSONRPCErrorError> {
    model.ok_or_else(|| invalid_request("Select a model when switching providers."))
}

pub(super) fn selected_effort<T>(
    changes_model: bool,
    effort: Option<Option<T>>,
) -> Option<Option<T>> {
    if changes_model && effort.is_none() {
        return Some(None);
    }
    effort
}
