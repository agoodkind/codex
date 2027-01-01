use super::*;

/// Capture the selected source's owner before starting work such as a turn or classification.
/// Request preparation returns the owner it actually used so callers can detect a source change.
pub fn request_auth_owner(provider: &dyn ModelProvider) -> Option<AuthOwner> {
    let auth_manager = provider.auth_manager();
    let owner = match provider.runtime_auth() {
        Some((runtime, _)) => {
            crate::select_runtime_provider(provider.info(), auth_manager.as_ref(), runtime)
                .ok()
                .map(|binding| binding.auth_owner())
        }
        None => auth_manager.map(|manager| manager.auth_owner()),
    }?;
    if let Ok(Some(gateway)) = provider.gateway_auth_manager() {
        let bindings = gateway
            .oauth_sessions()
            .map(|session| session.binding())
            .collect();
        return Some(owner.with_oauth(bindings));
    }
    Some(owner)
}

pub(super) fn command_revision(
    provider: &dyn ModelProvider,
    auth: Option<&CodexAuth>,
    revision: Option<u64>,
) -> Result<Option<u64>> {
    use std::hash::BuildHasher;
    use std::hash::RandomState;
    use std::sync::LazyLock;

    let info = provider.info();
    let export = info
        .gateway_oauth
        .as_ref()
        .is_some_and(GatewayOAuthConfig::uses_credential_export);
    if (!info.has_command_auth() && !export)
        || codex_protocol::launch_environment::snapshot().is_none()
    {
        return Ok(revision);
    }

    let bearer = if info.has_command_auth() {
        auth.and_then(CodexAuth::api_key)
    } else {
        None
    };
    let gateway = if export {
        provider
            .gateway_auth_manager()?
            .and_then(|manager| manager.cached_export())
    } else {
        None
    };
    static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    Ok(Some(HASHER.hash_one((revision, bearer, gateway))))
}
