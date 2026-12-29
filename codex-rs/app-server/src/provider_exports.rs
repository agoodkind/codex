//! [ag] Register the credential names for every configured provider.
use codex_core::config::Config;

pub(super) fn protect(config: &Config) {
    codex_protocol::launch_environment::protect_credentials(
        config
            .model_providers
            .values()
            .flat_map(|provider| provider.credential_variables()),
    );
}
