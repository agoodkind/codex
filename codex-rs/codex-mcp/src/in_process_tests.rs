use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use codex_config::McpServerConfig;
use codex_rmcp_client::InProcessTransportFactory;
use futures::future::BoxFuture;
use futures::future::FutureExt;
use serde_json::json;
use tokio::io::DuplexStream;

use crate::McpInProcessTransportProvider;
use crate::McpServerKey;
use crate::McpServerRegistration;
use crate::ResolvedMcpCatalog;

struct DummyTransport;

impl InProcessTransportFactory for DummyTransport {
    fn open(&self) -> BoxFuture<'static, io::Result<DuplexStream>> {
        async {
            let (client, _server) = tokio::io::duplex(64);
            Ok(client)
        }
        .boxed()
    }
}

#[test]
fn ag_in_process_transport_survives_materialization_for_matching_transport() {
    let config: McpServerConfig =
        serde_json::from_value(json!({"url": "http://127.0.0.1:0/codex_threads"}))
            .expect("valid placeholder config");
    let provider = McpInProcessTransportProvider::new(Arc::new(DummyTransport));
    let mut builder = ResolvedMcpCatalog::builder();
    builder.register(
        McpServerRegistration::from_extension(
            "codex_threads".to_string(),
            "daemon_threads_mcp",
            /*contribution_order*/ 0,
            config.clone(),
        )
        .with_in_process_transport(provider.clone()),
    );
    let catalog = builder.build();
    let materialized = catalog.with_materialized_servers(HashMap::from([(
        "codex_threads".to_string(),
        config,
    )]));
    let resolved = materialized
        .server(&McpServerKey::unscoped("codex_threads"))
        .expect("resolved in-process server");
    assert_eq!(resolved.in_process_transport(), Some(&provider));
    assert!(resolved.config().enabled);

    let different_transport: McpServerConfig =
        serde_json::from_value(json!({"url": "http://127.0.0.1:1/other"}))
            .expect("valid altered config");
    let retargeted = catalog.with_materialized_servers(HashMap::from([(
        "codex_threads".to_string(),
        different_transport,
    )]));
    let blocked = retargeted
        .server(&McpServerKey::unscoped("codex_threads"))
        .expect("retargeted server entry");
    assert_eq!(blocked.in_process_transport(), None);
    assert!(!blocked.config().enabled);
}
