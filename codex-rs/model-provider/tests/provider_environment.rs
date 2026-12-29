//! [ag] This binary isolates the daemon's process-wide launch environment.
use codex_http_client::HttpClientFactory;
use codex_http_client::OutboundProxyPolicy;
use codex_login::AuthManager;
use codex_login::CodexAuth;
use codex_model_provider::create_model_provider;
use codex_model_provider::resolve_request;
use codex_model_provider_info::WireApi;
use codex_model_provider_info::create_oss_provider_with_base_url;
use codex_models_manager::manager::RefreshStrategy;
use codex_protocol::error::CodexErrorDetails;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use codex_protocol::launch_environment::protect_credentials;
use codex_protocol::launch_environment::publish;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::collections::HashMap;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers::header;
use wiremock::matchers::path;

#[tokio::test]
async fn ag_provider_uses_launch_credentials_for_models_and_inference() {
    let server = MockServer::start().await;
    let home = tempfile::tempdir().unwrap();
    let mut info = create_oss_provider_with_base_url(&server.uri(), WireApi::Responses);
    // The initial snapshot must not read the test process PATH.
    assert!(std::env::var_os("PATH").is_some());
    info.env_key = Some("PATH".into());
    info.env_http_headers = Some(HashMap::from([
        ("x-project".into(), "PROJECT".into()),
        ("X-Api-Key".into(), "GATEWAY".into()),
    ]));
    let login =
        AuthManager::from_auth_for_testing(CodexAuth::create_dummy_chatgpt_auth_for_testing());
    publish(HashMap::new());
    protect_credentials(info.credential_variables());
    let provider = create_model_provider(info, Some(login));
    let models = provider.models_manager(home.path().into(), None);
    models.set_api_key_model_discovery_enabled(true);
    let factory = HttpClientFactory::new(OutboundProxyPolicy::ReqwestDefault);
    let request = || resolve_request(provider.as_ref(), None, None, factory.clone());
    let error = request().await.err().expect("an absent key must fail");
    assert!(matches!(error.details(), CodexErrorDetails::EnvVar(missing) if missing.var == "PATH"));
    assert!(provider.auth_manager().is_none());
    assert!(provider.info().build_header_map().unwrap().is_empty());

    let mut first = None;
    for value in ["first", "second"] {
        Mock::given(path("/models"))
            .and(header("authorization", format!("Bearer {value}")))
            .and(header("x-project", value))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"data": [{"id": value}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        publish(HashMap::from([
            ("PATH".into(), value.into()),
            ("GATEWAY".into(), value.into()),
            ("PROJECT".into(), value.into()),
        ]));
        let catalog = models
            .try_model_catalog_with_origins(RefreshStrategy::OnlineIfUncached, factory.clone())
            .await
            .unwrap();
        assert_eq!(catalog[0].slug.as_str(), value);
        let setup = request().await.unwrap();
        assert_eq!(setup.api_provider.headers["x-project"], value);
        assert_eq!(
            setup.api_auth.to_auth_headers().unwrap()["authorization"],
            format!("Bearer {value}")
        );
        assert_eq!(provider.auth().await.unwrap().api_key(), Some(value));
        let owner = setup.auth_owner.unwrap();
        if let Some((_, previous)) = &first {
            assert_ne!(&owner, previous);
        } else {
            first = Some((EnvironmentSnapshot::current(), owner));
        }
    }

    for launch in [
        HashMap::new(),
        HashMap::from([
            ("PATH".into(), String::new()),
            ("GATEWAY".into(), "  ".into()),
        ]),
    ] {
        publish(launch);
        let setup = request().await.unwrap();
        assert_eq!(
            setup.api_auth.to_auth_headers().unwrap()["authorization"],
            "Bearer second"
        );
        assert_eq!(setup.api_provider.headers["x-api-key"], "second");
        let cached = models
            .try_model_catalog_with_origins(RefreshStrategy::Offline, factory.clone())
            .await
            .unwrap();
        assert_eq!(cached[0].slug.as_str(), "second");
    }
    // Changing a routing header must not reuse the previous project's catalog.
    publish(HashMap::from([("PROJECT".into(), String::new())]));
    let other_project = models
        .try_model_catalog_with_origins(RefreshStrategy::Offline, factory.clone())
        .await
        .unwrap();
    assert!(other_project.is_empty());
    assert_eq!(EnvironmentSnapshot::current().vars()["PROJECT"], "");
    assert!(
        !provider
            .info()
            .build_header_map()
            .unwrap()
            .contains_key("x-project")
    );

    let (turn, owner) = first.unwrap();
    // The second key must not overwrite the first key's disk cache.
    let cached = turn
        .clone()
        .scope(models.try_model_catalog_with_origins(RefreshStrategy::Offline, factory.clone()))
        .await
        .unwrap();
    assert_eq!(cached[0].slug.as_str(), "first");
    let active = turn.scope(request()).await.unwrap();
    assert_eq!(active.auth_owner, Some(owner));
    assert_eq!(active.api_provider.headers["x-project"], "first");
    assert_eq!(
        active.api_auth.to_auth_headers().unwrap()["authorization"],
        "Bearer first"
    );
}
