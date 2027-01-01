//! Resolves the configured MCP OAuth store and pins that concrete source for one client lifecycle.
//! Retains the originating client for later background storage observations.

use super::telemetry;
use anyhow::Context;
use anyhow::Result;
use codex_config::types::AuthKeyringBackendKind;
use codex_config::types::OAuthCredentialsStoreMode;
#[cfg(target_os = "macos")]
use codex_credential_policy::Sharing;
use codex_keyring_store::KeyringStore;
use codex_otel::auth_storage::AuthStorageOriginator;
use codex_otel::auth_storage::Operation;
use codex_otel::auth_storage::Store;
use rmcp::transport::auth::AuthError;

use super::EnabledStoreMode;
use super::FallbackTokenEntry;
use super::KeyringOwner;
use super::OAuthKeyringLoadError;
use super::OAuthStore;
use super::OAuthStoreLock;
use super::OAuthStoreLockFailure;
use super::OAuthStoreWriteOperation;
use super::StoredOAuthTokens;
use super::compute_store_key;
use super::delete_oauth_tokens_from_direct_keyring;
use super::delete_oauth_tokens_from_file;
use super::delete_oauth_tokens_from_secrets_keyring;
use super::load_oauth_tokens_from_file;
use super::load_oauth_tokens_from_file_with_lock_held;
use super::load_oauth_tokens_from_keyring;
use super::load_oauth_tokens_from_secrets_keyring;
use super::normalized_file_oauth_credentials;
use super::normalized_oauth_credentials;
use super::read_fallback_file_unlocked;
use super::save_oauth_tokens_to_direct_keyring;
use super::save_oauth_tokens_to_file;
use super::save_oauth_tokens_to_secrets_keyring_with_lock_held;
use super::save_oauth_tokens_with_keyring;
use super::write_fallback_file;

// [ag] See fork.rs.
mod fork;
mod retirement; // [ag]
mod writes; // [ag]

/// Concrete credential store resolved for one MCP OAuth client lifecycle.
///
/// This is intentionally not durable. `Auto` may resolve differently in a later process, but a
/// client that loaded credentials from one store must reread, refresh, persist, and remove only
/// through that store. A mid-lifecycle backend failure is unexpected and must return an error
/// rather than falling back to another possibly stale refresh token.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolvedOAuthCredentialStore {
    pub(super) backend: Backend,
    owner: KeyringOwner,
    pub(super) mode: EnabledStoreMode,
    pub(super) kind: AuthKeyringBackendKind,
    pub(super) originator: AuthStorageOriginator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Backend {
    File,
    Keyring(AuthKeyringBackendKind),
}

// Telemetry metadata must not change credential identity or trigger a reconnect.
impl PartialEq for ResolvedOAuthCredentialStore {
    fn eq(&self, other: &Self) -> bool {
        self.backend == other.backend && self.owner == other.owner
    }
}
impl Eq for ResolvedOAuthCredentialStore {}

impl ResolvedOAuthCredentialStore {
    pub(crate) fn file() -> Self {
        Self {
            owner: KeyringOwner::Local,
            backend: Backend::File,
            mode: EnabledStoreMode::File,
            kind: AuthKeyringBackendKind::Direct,
            originator: AuthStorageOriginator::current(),
        }
    }

    pub(crate) fn keyring(kind: AuthKeyringBackendKind) -> Self {
        Self {
            owner: KeyringOwner::Local,
            backend: Backend::Keyring(kind),
            mode: EnabledStoreMode::Keyring,
            kind,
            originator: AuthStorageOriginator::current(),
        }
    }

    fn with_policy(mut self, mode: EnabledStoreMode, kind: AuthKeyringBackendKind) -> Self {
        self.mode = mode;
        self.kind = kind;
        self
    }

    /// Loads credentials only from this already-resolved authority.
    ///
    /// Unlike `resolve_oauth_tokens_from_store_policy`, this never evaluates configured
    /// `Auto` fallback policy.
    pub(crate) fn load<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        url: &str,
    ) -> Result<Option<StoredOAuthTokens>> {
        self.check_access(server_name, url)?;
        let mut observation = telemetry::resolved(self, Operation::Load);
        let result = self.originator.sync_scope(|| match self.backend {
            Backend::File => load_oauth_tokens_from_file(server_name, url)
                .context("failed to reread OAuth tokens from resolved file storage"),
            Backend::Keyring(keyring_backend_kind) => load_oauth_tokens_from_keyring(
                self.owner,
                keyring_store,
                keyring_backend_kind,
                server_name,
                url,
            )
            .map_err(anyhow::Error::from)
            .context(
                "failed to reread OAuth tokens from resolved keyring storage; refusing file fallback",
            ),
        });
        observation.record_load_attempt(telemetry::store(self), &result);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result
    }

    /// Reads the selected authority without waiting for its aggregate-store lock.
    pub(crate) fn try_load<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        url: &str,
    ) -> Result<Option<StoredOAuthTokens>> {
        self.check_access(server_name, url)?;
        match self.backend {
            Backend::File => {
                let _store_lock = OAuthStoreLock::try_acquire_for_read(OAuthStore::File)?;
                load_oauth_tokens_from_file_with_lock_held(server_name, url)
                    .map(|entry| entry.map(|(_, tokens)| tokens))
                    .context("failed to probe OAuth tokens from resolved file storage")
            }
            Backend::Keyring(AuthKeyringBackendKind::Direct) => {
                load_oauth_tokens_from_keyring(
                    self.owner,
                    keyring_store,
                    AuthKeyringBackendKind::Direct,
                    server_name,
                    url,
                )
                .map_err(anyhow::Error::from)
                .context(
                    "failed to reread OAuth tokens from resolved keyring storage; refusing file fallback",
                )
            }
            Backend::Keyring(AuthKeyringBackendKind::Secrets) => {
                let guard = OAuthStoreLock::try_acquire_for_read(OAuthStore::Secrets)?;
                load_oauth_tokens_from_secrets_keyring(
                    self.owner,
                    keyring_store,
                    server_name,
                    url,
                    guard,
                )
                .map_err(anyhow::Error::from)
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct ResolvedOAuthTokens {
    pub(crate) tokens: StoredOAuthTokens,
    pub(crate) store: ResolvedOAuthCredentialStore,
}

pub(crate) fn resolve_oauth_tokens_from_store_policy<K: KeyringStore + Clone + 'static>(
    keyring_store: &K,
    server_name: &str,
    url: &str,
    store_mode: OAuthCredentialsStoreMode,
    keyring_backend_kind: AuthKeyringBackendKind,
) -> Result<Option<ResolvedOAuthTokens>> {
    resolve(
        server_name,
        url,
        store_mode,
        keyring_backend_kind,
        |store| match store.backend {
            Backend::File => load_oauth_tokens_from_file(server_name, url),
            Backend::Keyring(kind) => {
                load_oauth_tokens_from_keyring(store.owner, keyring_store, kind, server_name, url)
                    .map_err(|error| match error {
                        OAuthKeyringLoadError::StoreLock(error) => error.into(),
                        OAuthKeyringLoadError::Backend(error) => error,
                    })
            }
        },
    )
}

pub(crate) fn try_resolve_oauth_tokens_from_store_policy<K: KeyringStore + Clone + 'static>(
    keyring_store: &K,
    server_name: &str,
    url: &str,
    store_mode: OAuthCredentialsStoreMode,
    keyring_backend_kind: AuthKeyringBackendKind,
) -> Result<Option<ResolvedOAuthTokens>> {
    resolve(
        server_name,
        url,
        store_mode,
        keyring_backend_kind,
        |store| store.try_load(keyring_store, server_name, url),
    )
}

// [ag] Startup and runtime probes must agree on the owner of a credential.
fn resolve(
    server_name: &str,
    url: &str,
    mode: OAuthCredentialsStoreMode,
    kind: AuthKeyringBackendKind,
    mut read: impl FnMut(ResolvedOAuthCredentialStore) -> Result<Option<StoredOAuthTokens>>,
) -> Result<Option<ResolvedOAuthTokens>> {
    let Some(mode) = EnabledStoreMode::from_config(mode) else {
        return Ok(None);
    };
    let mut observation = telemetry::policy(mode, kind, Operation::Load);
    let mut load = |store: ResolvedOAuthCredentialStore| {
        let result = read(store);
        observation.record_load_attempt(telemetry::store(store), &result);
        if matches!(store.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result.map(|tokens| tokens.map(|tokens| ResolvedOAuthTokens { tokens, store }))
    };
    let file = ResolvedOAuthCredentialStore::file().with_policy(mode, kind);
    if matches!(mode, EnabledStoreMode::File) {
        return load(file);
    }
    let local = ResolvedOAuthCredentialStore::keyring(kind).with_policy(mode, kind);
    let result = load(local);
    #[cfg(not(target_os = "macos"))]
    let _ = (server_name, url);
    #[cfg(target_os = "macos")]
    let result = match fork::sharing(server_name, url, &result)? {
        Sharing::Stop => return result,
        Sharing::TryShared => load(local.openai()),
        Sharing::KeepLocal => result,
    };
    fork::finish_read(mode, result, || load(file))
}
