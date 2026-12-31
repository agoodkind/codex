//! [ag] List command metadata and fetch instructions only when the user invokes a command.

mod skills;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_mcp_commands::Invocation;
use futures::future::join_all;
use rmcp::model::ServerResult;
use serde_json::Value;
use serde_json::json;
pub(crate) use skills::SkillFiles;

use super::McpResourceClient;
use crate::pagination::collect_paginated;
use crate::rmcp_client::ManagedClient;

impl McpResourceClient {
    pub async fn list_commands(&self) -> Result<Vec<Value>> {
        let connections = self.runtime.latest_connections();
        let servers = connections.list_available_server_capabilities(|key| {
            connections.resolve_server_name(key.name()) == Some(key)
        });
        let mut jobs = Vec::new();
        for (key, capabilities) in servers {
            for method in codex_mcp_commands::list_methods(&capabilities) {
                let server = key.name().to_owned();
                let connections = &connections;
                jobs.push(async move {
                    let result = async {
                        let (client, timeout) = connections.client_by_name(&server).await?;
                        list_entries(&client, timeout, &server, method).await
                    }
                    .await;
                    (server, method, result)
                });
            }
        }

        let mut entries = Vec::new();
        for (server, method, result) in join_all(jobs).await {
            match result {
                Ok(page) => entries.extend(page),
                Err(error) => {
                    tracing::warn!(%server, %method, "MCP command discovery failed: {error:#}")
                }
            }
        }
        codex_mcp_commands::sort_entries(&mut entries);
        Ok(entries)
    }

    pub async fn resolve_command(
        &self,
        server: &str,
        name: &str,
        skill_uri: Option<&str>,
        arguments: HashMap<String, String>,
    ) -> Result<String> {
        let connections = self.runtime.latest_connections();
        let (client, timeout) = connections.client_by_name(server).await?;
        let capabilities = connections
            .list_available_server_capabilities(|key| {
                connections.resolve_server_name(server) == Some(key)
            })
            .into_values()
            .next()
            .context("MCP server has not initialized")?;

        let content =
            match codex_mcp_commands::resolve(server, &capabilities, name, skill_uri, arguments)? {
                Invocation::Skill(uri) => skills::load(&client, timeout, server, name, uri).await?,
                Invocation::Prompt(params) => {
                    let result = request(&client, timeout, "prompts/get", params).await?;
                    codex_mcp_commands::prompt_text(result)?
                }
            };
        let current = self.runtime.latest_connections();
        ensure!(
            current
                .resolve_server_name(server)
                .is_some_and(|key| connections.shares_server_connection(&current, key)),
            "MCP server {server} changed during invocation. Select the command again."
        );
        Ok(content)
    }
}

async fn request(
    client: &ManagedClient,
    timeout: Option<Duration>,
    method: &str,
    mut params: Value,
) -> Result<ServerResult> {
    if let Some(lease) = client.connection_sharing.server_lease() {
        params["_meta"][crate::connection_pool::LEASE_META_KEY] = json!(lease.id);
    }
    client
        .with_lease_request(client.client.send_custom_request_with_timeout(
            method,
            Some(params),
            timeout,
        ))
        .await
        .with_context(|| format!("MCP {method} failed"))
}

async fn list_entries(
    client: &ManagedClient,
    timeout: Option<Duration>,
    server: &str,
    method: &str,
) -> Result<Vec<Value>> {
    collect_paginated(method, timeout, |page| async move {
        let mut params = json!({});
        if let Some(cursor) = page.and_then(|p| p.cursor) {
            params["cursor"] = json!(cursor);
        }
        let result = request(client, timeout, method, params).await?;
        codex_mcp_commands::entries(server, method, result)
    })
    .await
}

#[cfg(test)]
mod tests;
