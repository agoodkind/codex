use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_bedrock_selects_the_turn_bearer_and_region() {
    use codex_protocol::launch_environment::EnvironmentSnapshot;
    let provider = AmazonBedrockModelProvider::new(
        ModelProviderInfo::create_amazon_bedrock_provider(None),
        None,
    );
    for region in ["us-west-2", "us-east-1"] {
        let environment = EnvironmentSnapshot::from_vars(
            [
                ("AWS_BEARER_TOKEN_BEDROCK".into(), region.into()),
                ("AWS_REGION".into(), region.into()),
            ]
            .into(),
        );
        environment
            .scope(async {
                assert_eq!(
                    provider.runtime_base_url().await.unwrap(),
                    Some(mantle::base_url(region).unwrap())
                );
                let headers = provider
                    .api_auth()
                    .await
                    .unwrap()
                    .to_auth_headers()
                    .unwrap();
                assert_eq!(headers["authorization"], format!("Bearer {region}"));
            })
            .await;
    }
    let removed = EnvironmentSnapshot::from_vars(Default::default());
    assert_eq!(
        removed.scope(async { provider.auth_source() }).await,
        auth::BedrockAuthSource::AwsSdk
    );
}
