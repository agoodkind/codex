//! Loads AWS SDK configuration with the application's HTTP client.

use aws_config::BehaviorVersion;
use aws_config::SdkConfig;
use aws_config::meta::credentials as aws_chain;
use aws_credential_types::Credentials;
use aws_credential_types::provider::ProvideCredentials;
use aws_credential_types::provider::SharedCredentialsProvider;
use aws_credential_types::provider::error::CredentialsError;
use aws_runtime::env_config::file::EnvConfigFileKind;
use aws_runtime::env_config::file::EnvConfigFiles;
use aws_types::region::Region;
use codex_http_client::HttpClientFactory;
use codex_launch_environment::EnvironmentSnapshot;
use std::path::PathBuf;

use crate::AwsAuthConfig;
use crate::AwsAuthError;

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
pub(crate) struct EnvironmentKeys(Option<Credentials>);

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
fn sdk_environment_matches(environment: &EnvironmentSnapshot) -> bool {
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

pub(crate) async fn load_sdk_config(
    config: &AwsAuthConfig,
    factory: &HttpClientFactory,
) -> Result<SdkConfig, AwsAuthError> {
    if config.service.trim().is_empty() {
        return Err(AwsAuthError::EmptyService);
    }
    let mut loader = aws_config::defaults(BehaviorVersion::latest())
        .http_client(crate::transport::http_client(factory.clone()));
    // [ag] The SDK otherwise resolves missing values from the daemon process.
    if let Some(environment) =
        codex_launch_environment::snapshot().filter(|env| !sdk_environment_matches(env))
    {
        let vars = environment.vars();
        let profile = config
            .profile
            .as_ref()
            .or_else(|| vars.get("AWS_PROFILE"))
            .map_or("default", String::as_str);
        let files = profile_files(&environment);
        loader = loader
            .empty_test_environment()
            .profile_name(profile)
            .profile_files(files.clone());
        let region = config
            .region
            .as_ref()
            .or_else(|| vars.get("AWS_REGION"))
            .or_else(|| vars.get("AWS_DEFAULT_REGION"));
        let disable_metadata = vars
            .get("AWS_EC2_METADATA_DISABLED")
            .is_some_and(|value| value.eq_ignore_ascii_case("true"));
        if let Some(region) = region {
            loader = loader.region(Region::new(region.clone()));
        } else if disable_metadata {
            loader = loader.region(
                aws_config::profile::ProfileFileRegionProvider::builder()
                    .profile_name(profile)
                    .profile_files(files)
                    .build(),
            );
        }
        let use_container = vars.contains_key("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")
            || vars.contains_key("AWS_CONTAINER_CREDENTIALS_FULL_URI");
        if let Some(keys) = EnvironmentKeys::new(&environment).0 {
            loader = loader.credentials_provider(keys);
        } else if disable_metadata
            || use_container
            || vars.contains_key("AWS_WEB_IDENTITY_TOKEN_FILE")
        {
            let mut chain = aws_chain::CredentialsProviderChain::first_try(
                "Profile",
                crate::discovery::profile_credentials_provider(
                    profile,
                    region.map(String::as_str),
                    factory.clone(),
                ),
            );
            let provider = aws_config::provider_config::ProviderConfig::without_region()
                .with_region(region.cloned().map(Region::new))
                .with_http_client(crate::transport::http_client(factory.clone()));
            if let Some(path) = vars.get("AWS_WEB_IDENTITY_TOKEN_FILE")
                && let Some(role) = vars.get("AWS_ROLE_ARN")
            {
                let identity = aws_config::web_identity_token::StaticConfiguration {
                    web_identity_token_file: path.into(),
                    role_arn: role.clone(),
                    session_name: vars
                        .get("AWS_ROLE_SESSION_NAME")
                        .cloned()
                        .unwrap_or_else(|| "codex".to_owned()),
                };
                let web =
                    aws_config::web_identity_token::WebIdentityTokenCredentialsProvider::builder()
                        .configure(&provider)
                        .static_configuration(identity)
                        .build();
                chain = chain.or_else("WebIdentity", web);
            }
            if use_container {
                let ecs = crate::container::ContainerProvider::new(&environment, factory);
                chain = chain.or_else("EcsContainer", ecs);
            }
            loader = loader.credentials_provider(chain);
        }
    }
    if let Some(profile) = config.profile.as_ref() {
        loader = loader.profile_name(profile);
    }
    if let Some(region) = config.region.as_ref() {
        loader = loader.region(Region::new(region.clone()));
    }
    Ok(loader.load().await)
}

pub(crate) fn credentials_provider(
    sdk_config: &SdkConfig,
) -> Result<SharedCredentialsProvider, AwsAuthError> {
    sdk_config
        .credentials_provider()
        .ok_or(AwsAuthError::MissingCredentialsProvider)
}

pub(crate) fn resolved_region(sdk_config: &SdkConfig) -> Result<String, AwsAuthError> {
    sdk_config
        .region()
        .map(ToString::to_string)
        .ok_or(AwsAuthError::MissingRegion)
}
