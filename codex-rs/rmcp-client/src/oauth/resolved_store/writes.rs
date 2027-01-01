use super::*;

impl ResolvedOAuthCredentialStore {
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
        refresh_task: Option<tokio::task::Id>,
    ) -> Result<()> {
        self.check_access(server_name, &tokens.url)?;
        crate::oauth_refresh_telemetry::event(refresh_task, "persist");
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
        crate::oauth_refresh_telemetry::event(
            refresh_task,
            if result.is_ok() {
                "persisted"
            } else {
                "persist_failed"
            },
        );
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
