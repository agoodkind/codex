//! [ag] Exercise both installations against the same home and different Keychain services.

use super::*;
use codex_keyring_store::CredentialStoreError;
use pretty_assertions::assert_eq;
use pretty_assertions::assert_ne;

#[derive(Debug, Clone, Default)]
struct Services {
    fork: MockKeyringStore,
    upstream: MockKeyringStore,
}

impl Services {
    fn service(&self, service: &str) -> &MockKeyringStore {
        match service {
            "agoodkind-codex MCP Credentials" | "agoodkind-codex" => &self.fork,
            "Codex MCP Credentials" | "codex" => &self.upstream,
            _ => panic!("unexpected Keychain service"),
        }
    }
}

impl KeyringStore for Services {
    fn load(&self, service: &str, account: &str) -> Result<Option<String>, CredentialStoreError> {
        self.service(service).load(service, account)
    }
    fn save(&self, service: &str, account: &str, value: &str) -> Result<(), CredentialStoreError> {
        self.service(service).save(service, account, value)
    }
    fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialStoreError> {
        self.service(service).delete(service, account)
    }
}

#[test]
fn ag_keychain_refresh_stays_with_the_original_login_and_logout_preserves_openai() -> Result<()> {
    for kind in [
        AuthKeyringBackendKind::Direct,
        AuthKeyringBackendKind::Secrets,
    ] {
        let env = TempCodexHome::new();
        let store = Services::default();
        let original = sample_tokens();
        let name = &original.server_name;
        let url = &original.url;
        let resolve = || {
            resolve_oauth_tokens_from_store_policy(
                &store,
                name,
                url,
                OAuthCredentialsStoreMode::Auto,
                kind,
            )
        };
        let shared =
            || load_oauth_tokens_from_keyring(KeyringOwner::OpenAi, &store, kind, name, url);
        save_oauth_tokens_with_keyring(KeyringOwner::OpenAi, &store, kind, name, &original)?;
        let login = resolve()?.expect("existing OpenAI login");
        let mut refreshed = original.clone();
        refreshed
            .token_response
            .0
            .set_refresh_token(Some(RefreshToken::new("rotated".into())));
        login.store.save_with_refresh_telemetry(
            &store,
            name,
            Some(&login.tokens),
            &refreshed,
            /*refresh_task*/ None,
        )?;
        assert_tokens_match_without_expiry(&shared()?.unwrap(), &refreshed);

        save_oauth_tokens_auto(&store, kind, name, &original)?;
        assert!(login.store.load(&store, name, url).is_err());
        let local = resolve()?.expect("independent login");
        assert_ne!(local.store, login.store);
        assert_tokens_match_without_expiry(&local.tokens, &original);
        let probe = try_resolve_oauth_tokens_from_store_policy(
            &store,
            name,
            url,
            OAuthCredentialsStoreMode::Keyring,
            kind,
        )?
        .expect("runtime login");
        assert_eq!(probe.store, local.store);
        assert_tokens_match_without_expiry(&shared()?.unwrap(), &refreshed);
        if kind == AuthKeyringBackendKind::Secrets {
            assert!(env.path().join("secrets/mcp_oauth.age").is_file());
            assert!(env.path().join("secrets/agoodkind_mcp_oauth.age").is_file());
        }
        assert!(delete_login(
            &store,
            EnabledStoreMode::Auto,
            kind,
            name,
            url
        )?);
        assert!(resolve()?.is_none());
        assert!(login.store.load(&store, name, url).is_err());
        assert!(login.store.save(&store, name, &original).is_err());
        assert_tokens_match_without_expiry(&shared()?.unwrap(), &refreshed);
        assert!(!fallback_file_path()?.exists());
    }
    Ok(())
}

#[test]
fn ag_keychain_save_failure_never_writes_plaintext() -> Result<()> {
    let home = TempCodexHome::new();
    let tokens = sample_tokens();
    for (kind, account) in [
        (
            AuthKeyringBackendKind::Direct,
            compute_store_key(&tokens.server_name, &tokens.url)?,
        ),
        (
            AuthKeyringBackendKind::Secrets,
            codex_secrets::compute_keyring_account(
                home.path(),
                LocalSecretsNamespace::ForkMcpOAuth,
            ),
        ),
    ] {
        let store = Services::default();
        store.fork.set_error(
            &account,
            KeyringError::Invalid("injected".into(), "save".into()),
        );
        assert!(save_oauth_tokens_auto(&store, kind, &tokens.server_name, &tokens).is_err());
        assert!(!fallback_file_path()?.exists());
    }
    Ok(())
}

#[test]
fn ag_logout_stops_existing_clients_from_renewing_file_credentials_in_auto_mode() -> Result<()> {
    let _home = TempCodexHome::new();
    let store = Services::default();
    let tokens = sample_tokens();
    let kind = AuthKeyringBackendKind::Direct;
    let name = &tokens.server_name;
    let url = &tokens.url;
    save_oauth_tokens_to_file(&tokens)?;
    let resolve = || {
        resolve_oauth_tokens_from_store_policy(
            &store,
            name,
            url,
            OAuthCredentialsStoreMode::Auto,
            kind,
        )
    };
    let login = resolve()?.expect("Auto reads existing file credentials");
    delete_login(&store, EnabledStoreMode::Auto, kind, name, url)?;
    assert!(login.store.load(&store, name, url).is_err());
    assert!(
        login
            .store
            .save_with_refresh_telemetry(
                &store,
                name,
                Some(&tokens),
                &tokens,
                /*refresh_task*/ None
            )
            .is_err()
    );
    assert!(resolve()?.is_none());
    assert!(load_oauth_tokens_from_file(name, url)?.is_some());
    Ok(())
}

#[test]
fn ag_file_logout_skips_both_keychains() -> Result<()> {
    let _home = TempCodexHome::new();
    let store = Services::default();
    let tokens = sample_tokens();
    let kind = AuthKeyringBackendKind::Direct;
    for owner in [KeyringOwner::Local, KeyringOwner::OpenAi] {
        save_oauth_tokens_with_keyring(owner, &store, kind, &tokens.server_name, &tokens)?;
    }
    save_oauth_tokens_to_file(&tokens)?;
    assert!(delete_login(
        &store,
        EnabledStoreMode::File,
        kind,
        &tokens.server_name,
        &tokens.url
    )?);
    assert!(!fallback_file_path()?.exists());
    for owner in [KeyringOwner::Local, KeyringOwner::OpenAi] {
        let saved =
            load_oauth_tokens_from_keyring(owner, &store, kind, &tokens.server_name, &tokens.url)?;
        assert_tokens_match_without_expiry(&saved.unwrap(), &tokens);
    }
    Ok(())
}
