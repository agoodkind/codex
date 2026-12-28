use super::super::startup_network::WorkspaceRetries;
use super::super::startup_network::acquire_discovery;
use super::super::startup_network::retry_response;
use super::WorkspaceRoutingError;
use super::WorkspaceRoutingKey;
use codex_backend_client::AccountsCheckResponse;
use codex_backend_client::RequestError;
use codex_http_client::HttpError;
use codex_http_client::NetworkPolicyDenied;
use pretty_assertions::assert_eq;
use std::cell::Cell;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;

fn workspace(id: &str) -> WorkspaceRoutingKey {
    WorkspaceRoutingKey {
        auth_generation: 1,
        chatgpt_account_id: id.into(),
        discovery_override: None,
        effective_chatgpt_base_url: "https://chatgpt.com".into(),
        required_chatgpt_base_url: None,
    }
}

#[tokio::test(start_paused = true)]
async fn ag_startups_share_one_probe_per_deadline_and_reset_after_success() {
    let retries = WorkspaceRetries::default();
    let key = workspace("first");
    let probes = Cell::new(0);
    for (index, seconds) in [1, 2, 4, 8, 15, 15].into_iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(15);
        let discovery = Semaphore::new(1);
        let requests = (0..15).map(|_| async {
            let _permit = acquire_discovery(&discovery, deadline, true).await?;
            retries
                .check(&key, deadline, async {
                    probes.set(probes.get() + 1);
                    tokio::task::yield_now().await;
                    Err(HttpError::Timeout.into())
                })
                .await
        });
        for result in futures::future::join_all(requests).await {
            let WorkspaceRoutingError::NetworkUnavailable(delay) = result.unwrap_err() else {
                panic!("The terminal needs a retry deadline");
            };
            let response = retry_response(delay);
            assert_eq!(response.code, -32603);
            assert_eq!(
                response.data,
                Some(serde_json::json!({
                    "reason": "workspaceNetworkUnavailable",
                    "retryAfterMs": seconds * 1000,
                }))
            );
        }
        assert_eq!(probes.get(), index + 1);
        tokio::time::advance(Duration::from_secs(seconds)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    let recovered = retries
        .check(&key, deadline, async {
            Ok(AccountsCheckResponse {
                inventory_complete: true,
                accounts: Vec::new(),
                account_ordering: Vec::new(),
                default_account_id: None,
            })
        })
        .await
        .unwrap();
    assert!(recovered.is_ok());
    let result = retries
        .check(&key, deadline, async { Err(HttpError::Timeout.into()) })
        .await;
    assert_eq!(
        result.unwrap_err(),
        WorkspaceRoutingError::NetworkUnavailable(1000)
    );
}

#[tokio::test(start_paused = true)]
async fn ag_terminal_retries_when_another_check_outlasts_its_deadline() {
    let discovery = Semaphore::new(1);
    let leader = discovery.acquire().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let wait = acquire_discovery(&discovery, deadline, true);
    let result = tokio::time::timeout_at(deadline, wait).await.unwrap();
    assert_eq!(
        result.unwrap_err(),
        WorkspaceRoutingError::NetworkUnavailable(1000)
    );
    drop(leader);
    assert!(acquire_discovery(&discovery, deadline, true).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn ag_network_wait_is_scoped_to_the_workspace_and_auth_generation() {
    let retries = WorkspaceRetries::default();
    let key = workspace("first");
    let deadline = Instant::now() + Duration::from_secs(15);
    let result = retries.check(&key, deadline, std::future::pending()).await;
    assert_eq!(
        result.unwrap_err(),
        WorkspaceRoutingError::NetworkUnavailable(1000)
    );
    tokio::time::advance(Duration::from_millis(250)).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    let result = retries.check(&key, deadline, std::future::pending()).await;
    assert_eq!(
        result.unwrap_err(),
        WorkspaceRoutingError::NetworkUnavailable(750)
    );

    for other in [
        workspace("second"),
        WorkspaceRoutingKey {
            auth_generation: 2,
            ..key.clone()
        },
    ] {
        for error in [
            RequestError::Policy(NetworkPolicyDenied::Destination),
            RequestError::Other(anyhow::anyhow!("Malformed reply")),
            RequestError::UnexpectedStatus {
                method: "GET".into(),
                url: String::new(),
                status: http::StatusCode::UNAUTHORIZED,
                content_type: String::new(),
                body: String::new(),
                identity_error_code: None,
            },
        ] {
            let result = retries
                .check(&other, deadline, async { Err(error) })
                .await
                .unwrap();
            assert!(result.is_err());
        }
    }
}
