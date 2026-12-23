//! [ag] Fork additions to `resolved_store`.

use super::*;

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
        self.owner == KeyringOwner::OpenAi
            || (self.backend == Backend::File && matches!(self.mode, EnabledStoreMode::Auto))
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
