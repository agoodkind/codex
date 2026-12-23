//! [ag] Fork additions to `config`.

use aws_credential_types::Credentials;
use aws_credential_types::provider::ProvideCredentials;
use aws_credential_types::provider::error::CredentialsError;
use aws_runtime::env_config::file::EnvConfigFileKind;
use aws_runtime::env_config::file::EnvConfigFiles;
use codex_launch_environment::EnvironmentSnapshot;
use std::path::PathBuf;

// [ag] Supply the SDK with the files selected by this turn, including default paths.
pub(crate) fn profile_files(environment: &EnvironmentSnapshot) -> EnvConfigFiles {
    let vars = environment.vars();
    let home = vars.get("HOME").map(PathBuf::from);
    let mut files = EnvConfigFiles::builder();
    for (kind, name, default) in [
        (EnvConfigFileKind::Config, "AWS_CONFIG_FILE", ".aws/config"),
        (
            EnvConfigFileKind::Credentials,
            "AWS_SHARED_CREDENTIALS_FILE",
            ".aws/credentials",
        ),
    ] {
        let path = match vars.get(name) {
            Some(path) => match (path.strip_prefix("~/"), &home) {
                (Some(relative), Some(home)) => Some(home.join(relative)),
                _ => Some(PathBuf::from(path)),
            },
            None => home
                .as_ref()
                .map(|dir| dir.join(default))
                .filter(|path| path.exists()),
        };
        files = match path {
            Some(path) => files.with_file(kind, path),
            None => files.with_contents(kind, ""),
        };
    }
    files.build()
}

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
pub(crate) fn sdk_environment_matches(environment: &EnvironmentSnapshot) -> bool {
    let relevant =
        |key: &str| key.starts_with("AWS_") || matches!(key, "HOME" | "SECRET_ACCESS_KEY");
    let vars = environment.vars();
    let mut count = 0;
    for (key, value) in std::env::vars_os() {
        if let Some(key) = key.to_str().filter(|key| relevant(key)) {
            count += 1;
            if vars
                .get(key)
                .is_none_or(|expected| std::ffi::OsStr::new(expected) != value.as_os_str())
            {
                return false;
            }
        }
    }
    count == vars.keys().filter(|key| relevant(key)).count()
}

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
