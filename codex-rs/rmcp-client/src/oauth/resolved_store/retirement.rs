use super::*;

impl ResolvedOAuthCredentialStore {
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
}
