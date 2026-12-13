//! [ag] Read skill files through the same MCP client that supplied the manifest.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::ReadResourceRequestParams;
use rmcp::model::ResourceContents;
use rmcp::model::ServerResult;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use tokio::sync::RwLock;
use url::Url;

use super::request;
use crate::rmcp_client::ManagedClient;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Page {
    skills: Vec<Entry>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct GetResult {
    skill: Entry,
}

#[derive(Deserialize)]
struct Entry {
    uri: String,
    frontmatter: Value,
    resources: Resources,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Resources {
    Manifest(Vec<File>),
    Dynamic(String),
}

#[derive(Deserialize)]
struct File {
    uri: String,
    size: usize,
    digest: String,
}

pub(super) fn entries(server: &str, page: Page) -> Result<(Vec<Value>, Option<String>)> {
    let mut entries = Vec::new();
    for skill in page.skills {
        if skill.frontmatter["user-invocable"] == false {
            continue;
        }
        let name = skill.frontmatter["name"]
            .as_str()
            .context("Missing MCP skill name")?;
        let description = skill.frontmatter["description"]
            .as_str()
            .context("Missing MCP skill description")?;
        entries.push(json!({
            "server": server, "name": name, "description": description,
            "skillUri": skill.uri, "arguments": []
        }));
    }
    Ok((entries, page.next_cursor))
}

#[derive(Default)]
pub(crate) struct SkillFiles(RwLock<HashMap<String, Vec<File>>>);

impl SkillFiles {
    pub(crate) async fn verify(&self, uri: &str, contents: &[ResourceContents]) -> Result<()> {
        let manifests = self.0.read().await;
        for (root, files) in manifests.iter() {
            if uri.starts_with(root) {
                let file = files
                    .iter()
                    .find(|file| file.uri == uri)
                    .context("File absent from the active MCP skill manifest")?;
                match contents {
                    [ResourceContents::TextResourceContents { uri, text, .. }] => {
                        file.verify(uri, text.as_bytes())?
                    }
                    [ResourceContents::BlobResourceContents { uri, blob, .. }] => {
                        file.verify(uri, &STANDARD.decode(blob)?)?
                    }
                    _ => bail!("Expected a single MCP skill file"),
                }
            }
        }
        Ok(())
    }
}

impl File {
    fn verify(&self, uri: &str, bytes: &[u8]) -> Result<()> {
        ensure!(
            uri == self.uri
                && self.size == bytes.len()
                && self.digest == format!("sha256:{:x}", Sha256::digest(bytes)),
            "MCP skill file {uri} does not match its manifest. Invoke the skill again."
        );
        Ok(())
    }
}

impl Entry {
    fn verify(&self, name: &str, uri: &str, text: &str) -> Result<&str> {
        ensure!(
            self.uri == uri
                && self.frontmatter["name"] == name
                && self.frontmatter["description"].is_string()
                && self.frontmatter["user-invocable"] != false,
            "MCP skill metadata changed. Select the skill again."
        );
        let root = self
            .uri
            .strip_suffix("/SKILL.md")
            .context("Invalid MCP skill URI")?;
        ensure!(
            root.rsplit('/').next() == Some(name),
            "MCP skill directory does not match {name}"
        );
        let normalized = text.replace("\r\n", "\n");
        let body = normalized
            .strip_prefix("---\n")
            .context("Missing MCP skill frontmatter")?;
        let (header, _) = body
            .split_once("\n---\n")
            .context("Incomplete MCP skill frontmatter")?;
        ensure!(
            serde_yaml::from_str::<Value>(header)? == self.frontmatter,
            "MCP skill frontmatter does not match skills/get"
        );
        let directory = &self.uri[..self.uri.len() - "SKILL.md".len()];
        match &self.resources {
            Resources::Manifest(files) => {
                let mut seen = std::collections::HashSet::new();
                for file in files {
                    ensure!(
                        seen.insert(&file.uri)
                            && file.uri.starts_with(directory)
                            && Url::parse(&file.uri)?.as_str().starts_with(directory),
                        "Invalid or duplicate file in MCP skill manifest"
                    );
                }
                files
                    .iter()
                    .find(|file| file.uri == uri)
                    .context("Missing SKILL.md in MCP skill manifest")?
                    .verify(uri, text.as_bytes())?;
            }
            Resources::Dynamic(kind) => {
                ensure!(kind == "dynamic", "Unknown MCP skill manifest format")
            }
        }
        Ok(directory)
    }
}

pub(super) async fn load(
    client: &ManagedClient,
    timeout: Option<Duration>,
    server: &str,
    name: &str,
    uri: &str,
) -> Result<String> {
    let ServerResult::CustomResult(result) =
        request(client, timeout, "skills/get", json!({"uri": uri})).await?
    else {
        bail!("skills/get returned an unexpected response");
    };
    let GetResult { skill } = result.result_as()?;
    ensure!(
        skill.uri == uri
            && skill.frontmatter["name"] == name
            && skill.frontmatter["user-invocable"] != false,
        "MCP skill selection changed. Select the skill again."
    );
    let result = client
        .fetch_resource(ReadResourceRequestParams::new(uri.to_owned()), timeout)
        .await?;
    let [
        ResourceContents::TextResourceContents {
            uri: returned_uri,
            text,
            ..
        },
    ] = result.contents.as_slice()
    else {
        bail!("Expected a single text resource for the MCP skill");
    };
    ensure!(
        returned_uri == uri,
        "MCP server returned the wrong skill URI"
    );
    let directory = skill.verify(name, uri, text)?.to_owned();
    let mut manifests = client.tool_catalog.skill_files.0.write().await;
    match skill.resources {
        Resources::Manifest(files) => {
            manifests.insert(directory.clone(), files);
        }
        Resources::Dynamic(_) => {
            manifests.remove(&directory);
        }
    }
    Ok(format!(
        "Read supporting files with read_mcp_resource on MCP server {server}, resolving relative references under {directory}.\n\n{text}"
    ))
}
