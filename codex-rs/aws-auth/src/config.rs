//! Loads AWS SDK configuration with the application's HTTP client.

use aws_config::BehaviorVersion;
use aws_config::SdkConfig;
use aws_config::meta::credentials as aws_chain;
use aws_credential_types::provider::SharedCredentialsProvider;
use aws_types::region::Region;
use codex_http_client::HttpClientFactory;

use crate::AwsAuthConfig;
use crate::AwsAuthError;

// [ag] See fork.rs.
mod fork;
pub(crate) use fork::EnvironmentKeys;
pub(crate) use fork::profile_files;
use fork::sdk_environment_matches;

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
