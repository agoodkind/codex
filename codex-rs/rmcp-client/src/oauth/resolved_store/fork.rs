//! [ag] Fork additions to `resolved_store`.

use super::*;
use codex_credential_policy::CURRENT;
use codex_credential_policy::Probe;
use codex_credential_policy::Read;
#[cfg(target_os = "macos")]
use codex_credential_policy::Sharing;

fn probe(result: &Result<Option<ResolvedOAuthTokens>>) -> Probe {
    match result {
        Ok(Some(_)) => Probe::Found,
        Ok(None) => Probe::Missing,
        Err(error) if error.downcast_ref::<OAuthStoreLockFailure>().is_some() => Probe::Locked,
        #[cfg(target_os = "macos")]
        Err(error) if crate::oauth::interaction_required(error) => Probe::InteractionRequired,
        Err(_) => Probe::Failed,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn sharing(
    server_name: &str,
    url: &str,
    result: &Result<Option<ResolvedOAuthTokens>>,
) -> Result<Sharing> {
    if matches!(result, Ok(Some(_))) {
        return Ok(Sharing::KeepLocal);
    }
    let home = codex_utils_home_dir::find_codex_home()?;
    let allowed = crate::keychain::sharing_allowed(&home, &compute_store_key(server_name, url)?)?;
    Ok(CURRENT.after_local(probe(result), allowed))
}

pub(super) fn finish_read(
    mode: EnabledStoreMode,
    result: Result<Option<ResolvedOAuthTokens>>,
    read_file: impl FnOnce() -> Result<Option<ResolvedOAuthTokens>>,
) -> Result<Option<ResolvedOAuthTokens>> {
    match CURRENT.after_keyring(mode.policy(), probe(&result)) {
        Read::ReturnResult => result,
        Read::DeferConsent => Ok(None),
        Read::ReportKeyringError => result.context("failed to read OAuth tokens from keyring"),
        Read::TryFile => match result {
            Err(error) => read_file()
                .with_context(|| format!("failed to read OAuth tokens from keyring: {error}")),
            Ok(_) => read_file(),
        },
    }
}

impl ResolvedOAuthCredentialStore {
    #[cfg(target_os = "macos")]
    pub(in crate::oauth) fn openai(self) -> Self {
        Self {
            owner: KeyringOwner::OpenAi,
            ..self
        }
    }

    #[cfg(target_os = "macos")]
    pub(in crate::oauth) fn shared(self) -> bool {
        CURRENT.shared_store(
            self.mode.policy(),
            self.backend == Backend::File,
            self.owner == KeyringOwner::OpenAi,
        )
    }

    // [ag] A client created before logout must stop reading the shared login too.
    pub(in crate::oauth) fn check_access(self, server_name: &str, url: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        if self.shared() {
            anyhow::ensure!(
                crate::keychain::sharing_allowed(
                    &codex_utils_home_dir::find_codex_home()?,
                    &compute_store_key(server_name, url)?
                )?,
                "MCP login sharing stopped after logout"
            );
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (server_name, url);
        Ok(())
    }
}
