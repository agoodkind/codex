//! [ag] Fork additions to `config`.

use aws_credential_types::Credentials;
use aws_credential_types::provider::ProvideCredentials;
use aws_credential_types::provider::error::CredentialsError;
use aws_runtime::env_config::file::EnvConfigFileKind;
use aws_runtime::env_config::file::EnvConfigFiles;
use codex_launch_environment::EnvironmentSnapshot;
use std::path::PathBuf;

// [ag] Supply the SDK with the files selected by this turn, including default paths.
mod profiles; // [ag]
pub(crate) use profiles::profile_files;
pub(crate) use profiles::sdk_environment_matches;

// AWS profiles can explicitly select credential_source = Environment.
#[derive(Debug)]
pub(crate) struct EnvironmentKeys(pub(super) Option<Credentials>);

impl ProvideCredentials for EnvironmentKeys {
    fn provide_credentials<'a>(
        &'a self,
    ) -> aws_credential_types::provider::future::ProvideCredentials<'a>
    where
        Self: 'a,
    {
        aws_credential_types::provider::future::ProvideCredentials::ready(
            self.0
                .clone()
                .ok_or_else(|| CredentialsError::not_loaded("Missing AWS access keys")),
        )
    }
}

// [ag] The SDK reads the process environment internally. Keep the complete native
// chain when it would read exactly the settings selected for the current turn.
impl EnvironmentKeys {
    pub(crate) fn new(environment: &EnvironmentSnapshot) -> Self {
        let get = |name: &str| {
            environment
                .vars()
                .get(name)
                .filter(|value| !value.trim().is_empty())
                .cloned()
        };
        Self(
            get("AWS_ACCESS_KEY_ID")
                .zip(get("AWS_SECRET_ACCESS_KEY").or_else(|| get("SECRET_ACCESS_KEY")))
                .map(|(id, secret)| {
                    Credentials::new(
                        id,
                        secret,
                        get("AWS_SESSION_TOKEN"),
                        None,
                        "EnvironmentVariable",
                    )
                }),
        )
    }
}
