//! Resolves the configured MCP OAuth store and pins that concrete source for one client lifecycle.
//! Retains the originating client for later background storage observations.

use super::telemetry;
use anyhow::Context;
use anyhow::Result;
use codex_config::types::AuthKeyringBackendKind;
use codex_config::types::OAuthCredentialsStoreMode;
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

    #[cfg(target_os = "macos")]
    pub(super) fn openai(self) -> Self {
        Self {
            owner: KeyringOwner::OpenAi,
            ..self
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn shared(self) -> bool {
        self.owner == KeyringOwner::OpenAi
            || (self.backend == Backend::File && matches!(self.mode, EnabledStoreMode::Auto))
    }

    // [ag] A client created before logout must stop reading the shared login too.
    fn check_access(self, server_name: &str, url: &str) -> Result<()> {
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

    /// Saves credentials only to this already-resolved authority.
    pub(crate) fn save<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        tokens: &StoredOAuthTokens,
    ) -> Result<()> {
        self.check_access(server_name, &tokens.url)?;
        let mut observation = telemetry::resolved(self, Operation::Save);
        let result = self.originator.sync_scope(|| match self.backend {
            Backend::File => save_oauth_tokens_to_file(tokens),
            Backend::Keyring(keyring_backend_kind) => save_oauth_tokens_with_keyring(
                self.owner,
                keyring_store,
                keyring_backend_kind,
                server_name,
                tokens,
            ),
        });
        observation.record_save_attempt(telemetry::store(self), &result);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result
    }

    /// Persists a refresh to the pinned authority and records the refresh-persistence milestone.
    ///
    /// File replaces the matched row only if it still holds the expected credentials. Login
    /// writes continue to use the ordinary save path.
    pub(crate) fn save_with_refresh_telemetry<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        expected: Option<&StoredOAuthTokens>,
        tokens: &StoredOAuthTokens,
    ) -> Result<()> {
        self.check_access(server_name, &tokens.url)?;
        let mut observation = telemetry::resolved(self, Operation::RefreshPersist);
        let result = match self.backend {
            Backend::File => {
                let mut save = telemetry::resolved(self, Operation::Save);
                let result = self.originator.sync_scope(|| {
                    let _store_lock = OAuthStoreLock::acquire_for_write(
                        OAuthStore::File,
                        OAuthStoreWriteOperation::Save,
                    )?;
                    let (key, current) =
                        load_oauth_tokens_from_file_with_lock_held(server_name, &tokens.url)?
                            .ok_or(AuthError::AuthorizationRequired)?;
                    if normalized_oauth_credentials(Some(&current))
                        != normalized_file_oauth_credentials(expected)
                    {
                        return Err(AuthError::AuthorizationRequired.into());
                    }

                    let mut store =
                        read_fallback_file_unlocked()?.context("OAuth file disappeared")?;
                    // Keep the same matched row and stored identity, including legacy keys.
                    let entry = store
                        .get_mut(&key)
                        .context("OAuth file entry disappeared")?;
                    *entry = FallbackTokenEntry {
                        server_name: current.server_name,
                        server_url: current.url,
                        executor_owned: entry.executor_owned,
                        ..FallbackTokenEntry::from(tokens)
                    };
                    write_fallback_file(&store)
                });
                save.record_save_attempt(Store::File, &result);
                result
            }
            Backend::Keyring(_) => self.save(keyring_store, server_name, tokens),
        };
        observation.record_save_attempt(telemetry::store(self), &result);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result
    }

    /// Retires a rejected refresh token only while its durable snapshot still matches.
    ///
    /// File and Secrets keep one exclusive aggregate lock across the comparison and write,
    /// including against legacy writers that do not take the caller's refresh guard. Direct
    /// keyring callers must hold that guard and use a home-scoped enterprise credential.
    pub(crate) fn retire_refresh_token_if_matches<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        url: &str,
        expected: &StoredOAuthTokens,
    ) -> Result<()> {
        let mut observation = telemetry::resolved(self, Operation::Load);
        self.check_access(server_name, url)?;
        let mut store_lock = None;
        let mut file_key = None;
        let current = self.originator.sync_scope(|| -> Result<_> {
            match self.backend {
                Backend::File => {
                    store_lock = Some(OAuthStoreLock::acquire_for_write(
                        OAuthStore::File,
                        OAuthStoreWriteOperation::RetireRefreshToken,
                    )?);
                    Ok(
                        load_oauth_tokens_from_file_with_lock_held(server_name, url)?.map(
                            |(key, tokens)| {
                                file_key = Some(key);
                                tokens
                            },
                        ),
                    )
                }
                Backend::Keyring(AuthKeyringBackendKind::Secrets) => {
                    let guard = store_lock.insert(OAuthStoreLock::acquire_for_write(
                        OAuthStore::Secrets,
                        OAuthStoreWriteOperation::RetireRefreshToken,
                    )?);
                    load_oauth_tokens_from_secrets_keyring(
                        self.owner,
                        keyring_store,
                        server_name,
                        url,
                        guard,
                    )
                    .map_err(anyhow::Error::from)
                }
                Backend::Keyring(AuthKeyringBackendKind::Direct) => load_oauth_tokens_from_keyring(
                    self.owner,
                    keyring_store,
                    AuthKeyringBackendKind::Direct,
                    server_name,
                    url,
                )
                .map_err(anyhow::Error::from),
            }
        });
        observation.record_load_attempt(telemetry::store(self), &current);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &current
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        drop(observation);
        let current = current?;
        if normalized_oauth_credentials(current.as_ref())
            != normalized_oauth_credentials(Some(expected))
        {
            return Ok(());
        }
        let mut retired = expected.clone();
        retired.token_response.0.set_refresh_token(None);
        let mut observation = telemetry::resolved(self, Operation::Save);
        let result = match self.backend {
            Backend::File => {
                let mut store = read_fallback_file_unlocked()?.context("OAuth file disappeared")?;
                // Reuse the key we compared: another binary may compute a different key.
                let key = file_key.context("missing loaded OAuth file key")?;
                store
                    .get_mut(&key)
                    .context("OAuth file entry disappeared")?
                    .refresh_token = None;
                write_fallback_file(&store)
            }
            Backend::Keyring(AuthKeyringBackendKind::Secrets) => {
                let serialized =
                    serde_json::to_string(&retired).context("failed to serialize OAuth tokens")?;
                save_oauth_tokens_to_secrets_keyring_with_lock_held(
                    self.owner,
                    keyring_store,
                    server_name,
                    &retired,
                    &serialized,
                )
            }
            Backend::Keyring(AuthKeyringBackendKind::Direct) => {
                save_oauth_tokens_to_direct_keyring(
                    self.owner,
                    keyring_store,
                    server_name,
                    &retired,
                )
            }
        };
        observation.record_save_attempt(telemetry::store(self), &result);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result
    }

    /// Deletes credentials only from this already-resolved authority.
    pub(crate) fn delete<K: KeyringStore + Clone + 'static>(
        self,
        keyring_store: &K,
        server_name: &str,
        url: &str,
    ) -> Result<bool> {
        #[cfg(target_os = "macos")]
        if self.shared() {
            crate::keychain::stop_sharing(
                &codex_utils_home_dir::find_codex_home()?,
                &compute_store_key(server_name, url)?,
            )?;
            return Ok(true);
        }
        let mut observation = telemetry::resolved(self, Operation::Delete);
        let result = self.originator.sync_scope(|| match self.backend {
            Backend::File => compute_store_key(server_name, url)
                .and_then(|key| delete_oauth_tokens_from_file(server_name, url, &key)),
            Backend::Keyring(AuthKeyringBackendKind::Direct) => {
                delete_oauth_tokens_from_direct_keyring(keyring_store, server_name, url)
            }
            Backend::Keyring(AuthKeyringBackendKind::Secrets) => {
                delete_oauth_tokens_from_secrets_keyring(keyring_store, server_name, url)
            }
        });
        observation.record_delete_attempt(telemetry::store(self), &result);
        if matches!(self.backend, Backend::Keyring(_))
            && let Err(error) = &result
        {
            telemetry::record_secure_error(&mut observation, error.as_ref());
        }
        result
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
    let result = if matches!(result, Ok(Some(_))) {
        result
    } else {
        let home = codex_utils_home_dir::find_codex_home()?;
        if !crate::keychain::sharing_allowed(&home, &compute_store_key(server_name, url)?)? {
            return result;
        }
        match result {
            Ok(None) => load(local.openai()),
            other => other,
        }
    };
    match result {
        Ok(Some(tokens)) => Ok(Some(tokens)),
        Err(error) if error.downcast_ref::<OAuthStoreLockFailure>().is_some() => Err(error),
        #[cfg(target_os = "macos")]
        Err(error) if super::interaction_required(&error) => Ok(None),
        result if matches!(mode, EnabledStoreMode::Keyring) => {
            result.context("failed to read OAuth tokens from keyring")
        }
        Ok(None) => load(file),
        Err(error) => {
            load(file).with_context(|| format!("failed to read OAuth tokens from keyring: {error}"))
        }
    }
}
