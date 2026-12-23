//! [ag] Fork additions to `ema_identity`.

use super::*;

impl StoredOAuthCredentialSnapshot {
    // [ag] Check OpenAI's grant version as well as the fork's local logout marker.
    #[cfg(target_os = "macos")]
    pub(in crate::oauth) fn shared_version(
        &self,
        lock: &RefreshCredentialLock,
    ) -> Result<Option<EnterpriseOAuthGeneration>> {
        if !self.store.shared() {
            return Ok(None);
        }
        EnterpriseOAuthGenerationFile::open(
            &self.credentials.server_name,
            &self.credentials.url,
            EnterpriseOAuthGenerationKind::SharedCredential,
            lock,
        )?
        .current()
    }
}

impl EmaCredentialSnapshot {
    pub(in crate::oauth) fn matches_version(
        &self,
        versions: &EnterpriseOAuthGenerationFile,
        _lock: &RefreshCredentialLock,
    ) -> Result<bool> {
        #[cfg(target_os = "macos")]
        if self.snapshot.shared_version(_lock)? != self.shared_version {
            return Ok(false);
        }
        Ok(versions.current()?.as_ref() == Some(&self.version))
    }
}
