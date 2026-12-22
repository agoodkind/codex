#![cfg(test)]

//! Unit tests for the crate and its related test suites.

use std::time::Duration;
use std::time::UNIX_EPOCH;

use aws_credential_types::Credentials;
use aws_credential_types::provider::error::CredentialsError;
use pretty_assertions::assert_eq;

use super::*;

fn test_context(session_token: Option<&str>) -> AwsAuthContext {
    AwsAuthContext {
        network_policy: Default::default(),
        credentials_provider: SharedCredentialsProvider::new(Credentials::new(
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            session_token.map(str::to_string),
            /*expires_after*/ None,
            "unit-test",
        )),
        region: "us-east-1".to_string(),
        service: "bedrock".to_string(),
    }
}

pub(super) fn test_request() -> AwsRequestToSign {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    headers.insert("x-test-header", http::HeaderValue::from_static("present"));
    AwsRequestToSign {
        method: Method::POST,
        url: "https://bedrock-runtime.us-east-1.amazonaws.com/v1/responses".to_string(),
        headers,
        body: Bytes::from_static(br#"{"model":"openai.gpt-oss-120b-1:0"}"#),
    }
}

#[tokio::test]
async fn ag_aws_sdk_uses_launch_keys_and_resolves_profiles_after_removal() {
    use codex_launch_environment::EnvironmentSnapshot;
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("config");
    std::fs::write(&file, "[profile local]\nregion = us-west-2\naws_access_key_id = local\naws_secret_access_key = test\n").unwrap();
    let config = AwsAuthConfig {
        profile: None,
        region: None,
        service: "bedrock".into(),
    };
    let factory = codex_http_client::HttpClientFactory::new(
        codex_http_client::OutboundProxyPolicy::ReqwestDefault,
    );
    let mut vars = std::collections::HashMap::from([
        ("AWS_EC2_METADATA_DISABLED".to_string(), "true".to_string()),
        ("AWS_CONFIG_FILE".into(), file.to_str().unwrap().to_string()),
        ("AWS_PROFILE".into(), "local".into()),
    ]);
    let profile = EnvironmentSnapshot::from_vars(vars.clone());
    for region in ["us-east-1", "eu-central-1"] {
        vars.insert("AWS_REGION".into(), region.into());
        vars.insert("AWS_ACCESS_KEY_ID".into(), region.into());
        vars.insert("AWS_SECRET_ACCESS_KEY".into(), "test".into());
        vars.insert("AWS_SESSION_TOKEN".into(), region.into());
        let context = EnvironmentSnapshot::from_vars(vars.clone())
            .scope(AwsAuthContext::load(config.clone(), factory.clone()))
            .await
            .unwrap();
        assert_eq!(context.region(), region);
        let signed = context.sign(test_request()).await.unwrap();
        assert_eq!(signed.headers["x-amz-security-token"], region);
    }
    profile
        .scope(async {
            assert_eq!(discover_aws_profiles().await.unwrap()[0].name, "local");
            let context = AwsAuthContext::load(config, factory).await.unwrap();
            assert_eq!(context.region(), "us-west-2");
            let signed = context.sign(test_request()).await.unwrap();
            assert!(
                signed.headers["authorization"]
                    .to_str()
                    .unwrap()
                    .contains("Credential=local/")
            );
            assert!(!signed.headers.contains_key("x-amz-security-token"));
        })
        .await;
}

#[tokio::test]
async fn ag_container_credentials_follow_each_turn() {
    use codex_launch_environment::EnvironmentSnapshot;
    use wiremock::Mock;
    use wiremock::MockServer;
    use wiremock::ResponseTemplate;
    use wiremock::matchers::header;
    use wiremock::matchers::path;

    let server = MockServer::start().await;
    let factory = codex_http_client::HttpClientFactory::new(
        codex_http_client::OutboundProxyPolicy::ReqwestDefault,
    );
    let config = AwsAuthConfig {
        profile: None,
        region: Some("us-east-1".into()),
        service: "bedrock".into(),
    };
    let mut vars = std::collections::HashMap::from([(
        "AWS_EC2_METADATA_DISABLED".to_string(),
        "true".to_string(),
    )]);
    let empty = EnvironmentSnapshot::from_vars(vars.clone());
    let mut contexts = Vec::new();
    for name in ["one", "two"] {
        let response = serde_json::json!({
            "AccessKeyId": name,
            "SecretAccessKey": name,
            "Token": name,
            "Expiration": "2099-12-01T00:00:00Z"
        });
        Mock::given(path(format!("/{name}")))
            .and(header("authorization", name))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&server)
            .await;
        vars.insert(
            "AWS_CONTAINER_CREDENTIALS_FULL_URI".into(),
            format!("{}/{name}", server.uri()),
        );
        vars.insert("AWS_CONTAINER_AUTHORIZATION_TOKEN".into(), name.into());
        let turn = EnvironmentSnapshot::from_vars(vars.clone());
        let context = turn
            .clone()
            .scope(AwsAuthContext::load(config.clone(), factory.clone()))
            .await
            .unwrap();
        contexts.push((turn, context, name));
    }
    let removed = empty
        .clone()
        .scope(AwsAuthContext::load(config, factory))
        .await
        .unwrap();
    assert!(empty.scope(removed.sign(test_request())).await.is_err());
    for (turn, context, name) in contexts {
        let signed = turn.scope(context.sign(test_request())).await.unwrap();
        assert_eq!(signed.headers["x-amz-security-token"], name);
    }
}

#[tokio::test]
async fn sign_adds_sigv4_headers_and_preserves_existing_headers() {
    let signed = test_context(/*session_token*/ None)
        .sign_at(
            test_request(),
            UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        )
        .await
        .expect("request should sign");

    assert_eq!(
        signing::header_value(&signed.headers, http::header::CONTENT_TYPE.as_str()),
        Some("application/json".to_string())
    );
    assert_eq!(
        signing::header_value(&signed.headers, "x-test-header"),
        Some("present".to_string())
    );
    assert_eq!(
        signed.url,
        "https://bedrock-runtime.us-east-1.amazonaws.com/v1/responses"
    );
    assert!(
        signing::header_value(&signed.headers, http::header::AUTHORIZATION.as_str())
            .is_some_and(|value| value.starts_with("AWS4-HMAC-SHA256 "))
    );
    assert!(signing::header_value(&signed.headers, "x-amz-date").is_some());
}

#[tokio::test]
async fn credentials_provider_adapter_converts_keys_and_provider_failures() {
    #[derive(Debug)]
    struct TestCredentialsProvider(Result<AwsAccessKeys, std::io::ErrorKind>);

    impl AwsCredentialsProvider for TestCredentialsProvider {
        async fn credentials(&self) -> std::io::Result<AwsAccessKeys> {
            self.0
                .clone()
                .map_err(|kind| std::io::Error::new(kind, "credential export failed"))
        }
    }

    let credentials = AwsCredentialsProviderAdapter(
        Arc::new(TestCredentialsProvider(Ok(AwsAccessKeys {
            access_key_id: "access-key-id".to_string(),
            secret_access_key: "secret-access-key".to_string(),
            session_token: Some("session-token".to_string()),
        }))),
        Default::default(),
    )
    .provide_credentials()
    .await
    .expect("exported credentials should be available");

    assert_eq!(
        credentials,
        Credentials::new(
            "access-key-id",
            "secret-access-key",
            Some("session-token".to_string()),
            /*expires_after*/ None,
            "codex-bedrock-credential-export",
        )
    );

    for (kind, retryable) in [
        (std::io::ErrorKind::Other, true),
        (std::io::ErrorKind::TimedOut, true),
        (std::io::ErrorKind::InvalidData, false),
        (std::io::ErrorKind::InvalidInput, false),
        (std::io::ErrorKind::NotFound, false),
        (std::io::ErrorKind::PermissionDenied, false),
    ] {
        let error = AwsCredentialsProviderAdapter(
            Arc::new(TestCredentialsProvider(Err(kind))),
            Default::default(),
        )
        .provide_credentials()
        .await
        .expect_err("credential export failure should be propagated");
        let error = AwsAuthError::Credentials(error);
        assert_eq!(
            (
                error.is_retryable(),
                error
                    .credentials_provider_error()
                    .map(|error| (error.kind(), error.to_string())),
            ),
            (
                retryable,
                Some((kind, "credential export failed".to_string()))
            ),
        );
    }
}

#[test]
fn credentials_provider_failures_are_retryable() {
    assert!(
        AwsAuthError::Credentials(CredentialsError::provider_error("temporarily unavailable"))
            .is_retryable()
    );
    assert!(
        AwsAuthError::Credentials(CredentialsError::provider_timed_out(Duration::from_secs(1)))
            .is_retryable()
    );
}

#[test]
fn deterministic_aws_auth_errors_are_not_retryable() {
    assert!(!AwsAuthError::EmptyService.is_retryable());
    assert!(!AwsAuthError::MissingProfile.is_retryable());
    assert!(!AwsAuthError::Credentials(CredentialsError::not_loaded_no_source()).is_retryable());
    assert!(
        !AwsAuthError::Credentials(CredentialsError::invalid_configuration("bad profile"))
            .is_retryable()
    );
    assert!(
        !AwsAuthError::Credentials(CredentialsError::unhandled("unexpected response"))
            .is_retryable()
    );
}

#[tokio::test]
async fn sign_includes_session_token_when_credentials_have_one() {
    let signed = test_context(Some("session-token"))
        .sign_at(
            test_request(),
            UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        )
        .await
        .expect("request should sign");

    assert_eq!(
        signing::header_value(&signed.headers, "x-amz-security-token"),
        Some("session-token".to_string())
    );
}

#[tokio::test]
async fn load_rejects_invalid_configuration() {
    let config = AwsAuthConfig {
        profile: None,
        region: None,
        service: "   ".to_string(),
    };
    let err = AwsAuthContext::load(
        config,
        codex_http_client::HttpClientFactory::new(
            codex_http_client::OutboundProxyPolicy::ReqwestDefault,
        ),
    )
    .await
    .expect_err("empty service should be rejected");

    assert_eq!(err.to_string(), "AWS service name must not be empty");

    let config = AwsAuthConfig {
        profile: None,
        region: Some("us-east-1".to_string()),
        service: "bedrock".to_string(),
    };
    let err = AwsAuthContext::load_profile(
        config,
        codex_http_client::HttpClientFactory::new(
            codex_http_client::OutboundProxyPolicy::ReqwestDefault,
        ),
    )
    .await
    .expect_err("profile auth should require a configured profile");

    assert_eq!(err.to_string(), "AWS profile must be configured");
}

#[path = "network_policy_tests.rs"]
mod network_policy_tests;
