//! [ag] List command metadata and fetch instructions only when the user invokes a command.

mod skills;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use futures::future::join_all;
use rmcp::model::ContentBlock;
use rmcp::model::GetPromptResult;
use rmcp::model::Prompt;
use rmcp::model::ResourceContents;
use rmcp::model::ServerResult;
use serde_json::Value;
use serde_json::json;
pub(crate) use skills::SkillFiles;

use super::McpResourceClient;
use crate::pagination::collect_paginated;
use crate::rmcp_client::ManagedClient;

const SKILLS_EXTENSION: &str = "io.modelcontextprotocol/skills";

fn supports_skills(capabilities: &Value) -> bool {
    capabilities["resources"].is_object()
        && capabilities["extensions"][SKILLS_EXTENSION].is_object()
}

impl McpResourceClient {
    pub async fn list_commands(&self) -> Result<Vec<Value>> {
        let connections = self.runtime.latest_connections();
        let servers = connections.list_available_server_capabilities(|key| {
            connections.resolve_server_name(key.name()) == Some(key)
        });
        let mut jobs = Vec::new();
        for (key, capabilities) in servers {
            for (enabled, method) in [
                (capabilities["prompts"].is_object(), "prompts/list"),
                (supports_skills(&capabilities), "skills/list"),
            ] {
                if enabled {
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
        fn key(v: &Value) -> (Option<&str>, Option<&str>, Option<&str>) {
            (
                v["server"].as_str(),
                v["name"].as_str(),
                v["skillUri"].as_str(),
            )
        }
        entries.sort_by(|a, b| key(a).cmp(&key(b)));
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

        let content = if let Some(uri) = skill_uri {
            ensure!(
                supports_skills(&capabilities),
                "{server} does not offer MCP skills"
            );
            skills::load(&client, timeout, server, name, uri).await?
        } else {
            ensure!(
                capabilities["prompts"].is_object(),
                "{server} does not offer MCP prompts"
            );
            let params = json!({"name": name, "arguments": arguments});
            let ServerResult::GetPromptResult(prompt) =
                request(&client, timeout, "prompts/get", params).await?
            else {
                bail!("prompts/get returned an unexpected response");
            };
            prompt_text(prompt)?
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
        match request(client, timeout, method, params).await? {
            ServerResult::ListPromptsResult(result) if method == "prompts/list" => Ok((
                result
                    .prompts
                    .into_iter()
                    .map(|p| prompt_entry(server, p))
                    .collect(),
                result.next_cursor,
            )),
            ServerResult::CustomResult(result) if method == "skills/list" => {
                skills::entries(server, result.result_as()?)
            }
            _ => bail!("{method} returned an unexpected response"),
        }
    })
    .await
}

fn prompt_entry(server: &str, prompt: Prompt) -> Value {
    let arguments: Vec<_> = prompt
        .arguments
        .into_iter()
        .flatten()
        .map(|arg| json!({"name":arg.name, "required":arg.required == Some(true)}))
        .collect();
    json!({
        "server": server, "name": prompt.name, "description": prompt.description,
        "skillUri": null, "arguments": arguments
    })
}

fn prompt_text(prompt: GetPromptResult) -> Result<String> {
    let mut messages = Vec::new();
    for message in prompt.messages {
        let text = match message.content {
            ContentBlock::Text(content) => content.text,
            ContentBlock::Resource(resource) => match resource.resource {
                ResourceContents::TextResourceContents { text, .. } => text,
                _ => bail!("The prompt contains a binary resource"),
            },
            ContentBlock::ResourceLink(resource) => resource.uri,
            _ => bail!("The prompt contains unsupported non-text content"),
        };
        messages.push(text);
    }
    let text = messages.join("\n\n");
    ensure!(
        !text.trim().is_empty(),
        "The MCP prompt returned empty instructions"
    );
    Ok(text)
}

#[cfg(test)]
mod tests;
