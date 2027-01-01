use crate::error_code::invalid_request;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_app_server_protocol::ThreadResumeParams;

pub(super) fn take_temporary_restart(
    params: &mut ThreadResumeParams,
) -> Result<Option<uuid::Uuid>, JSONRPCErrorError> {
    params
        .config
        .as_mut()
        .and_then(|config| config.remove("__codex_temporary_restart"))
        .map(|value| {
            serde_json::from_value::<uuid::Uuid>(value)
                .map_err(|_| invalid_request("Invalid temporary chat restart"))
        })
        .transpose()
}

pub(super) fn take_interrupted_turn(
    params: &mut ThreadResumeParams,
    has_ticket: bool,
) -> Option<String> {
    let hint = params.config.as_mut()?.remove("__codex_recover_turn")?;
    if params.history.is_some() || params.path.is_some() || has_ticket {
        return None;
    }
    hint.as_str().map(str::to_owned)
}
