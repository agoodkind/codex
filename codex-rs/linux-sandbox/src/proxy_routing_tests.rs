//! Verify proxy route planning, attribution handling, URL rewriting, and bridge cleanup.

use super::ConnectionSlots;
use super::PROXY_ATTRIBUTION_TOKEN_ENV_KEY;
use super::ProxyRouteEntry;
use super::ProxyRouteSpec;
use super::extract_attribution_token_and_plan;
use super::proxy_bidirectional;
use crate::seccomp::ProxyRouting;
use async_lock::Semaphore;
use pretty_assertions::assert_eq;
use std::collections::HashMap;
use std::io::Read;
use std::io::Write;
use std::net::Ipv4Addr;
use std::net::Shutdown;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn a_reset_on_either_side_releases_the_bridge_permit() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let connect = || {
        let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (peer, listener.accept().unwrap().0)
    };
    for reset_upstream in [false, true] {
        let (reset_peer, reset_socket) = connect();
        let (idle_peer, idle_socket) = connect();
        let slots = ConnectionSlots(Arc::new(Semaphore::new(1)));
        let (upstream, client) = if reset_upstream {
            (reset_socket, idle_socket)
        } else {
            (idle_socket, reset_socket)
        };
        let (done, result) = tokio::sync::oneshot::channel();
        slots.spawn(ProxyRouting::Explicit, move || {
            let _ = done.send(proxy_bidirectional(upstream, client));
        });
        rustix::net::sockopt::set_socket_linger(&reset_peer, Some(Duration::ZERO)).unwrap();
        drop(reset_peer);

        let _permit = tokio::time::timeout(Duration::from_secs(5), slots.0.acquire())
            .await
            .expect("bridge must release its permit while the other peer is still open");
        assert!(result.await.unwrap().is_err());
        drop(idle_peer);
    }
}

#[test]
fn upload_failure_drains_the_pending_response() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut server = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let upstream = listener.accept().unwrap().0;
    let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let client = listener.accept().unwrap().0;

    server.write_all(b"response").unwrap();
    assert!(upstream.peek(&mut [0]).unwrap() > 0);
    rustix::net::sockopt::set_socket_linger(&server, Some(Duration::ZERO)).unwrap();
    drop(server);
    peer.write_all(b"upload").unwrap();
    peer.shutdown(Shutdown::Write).unwrap();
    assert!(proxy_bidirectional(upstream, client).is_err());
    let mut response = Vec::new();
    peer.read_to_end(&mut response).unwrap();
    assert_eq!(response, b"response");
}

#[test]
fn attribution_token_is_extracted_before_proxy_route_planning() {
    let mut env = HashMap::new();
    env.insert(
        "HTTP_PROXY".to_string(),
        "http://127.0.0.1:43128".to_string(),
    );
    env.insert(
        PROXY_ATTRIBUTION_TOKEN_ENV_KEY.to_string(),
        "exec-token".to_string(),
    );

    let (attribution_token, plan) =
        extract_attribution_token_and_plan(env, &[43128]).expect("authorized route");

    assert_eq!(attribution_token.as_deref(), Some("exec-token"));
    assert_eq!(
        plan,
        super::ProxyRoutePlan {
            routes: vec![super::PlannedProxyRoute {
                env_key: "HTTP_PROXY".to_string(),
                endpoint: "127.0.0.1:43128"
                    .parse::<SocketAddr>()
                    .expect("valid socket"),
            }],
            has_proxy_config: true,
        }
    );
}

#[test]
fn proxy_route_spec_serialization_omits_proxy_urls() {
    let spec = ProxyRouteSpec {
        routes: vec![ProxyRouteEntry {
            env_key: "HTTP_PROXY".to_string(),
            control_fd: 3,
        }],
    };
    let serialized = serde_json::to_string(&spec).expect("proxy route spec should serialize");

    assert_eq!(
        serialized,
        r#"{"routes":[{"env_key":"HTTP_PROXY","control_fd":3}]}"#
    );
}
