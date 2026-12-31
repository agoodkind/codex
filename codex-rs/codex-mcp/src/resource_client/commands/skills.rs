//! [ag] Read skill files through the same MCP client that supplied the manifest.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codex_mcp_commands::skills;
use rmcp::model::ReadResourceRequestParams;
use rmcp::model::ResourceContents;
use rmcp::model::SkillResource;
use rmcp::model::SkillResources;
use serde_json::json;
use tokio::sync::RwLock;
use url::Url;

use super::request;
use crate::rmcp_client::ManagedClient;

#[derive(Default)]
pub(crate) struct SkillFiles(RwLock<HashMap<String, Vec<SkillResource>>>);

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
                        verify_file(file, uri, text.as_bytes())?
                    }
                    [ResourceContents::BlobResourceContents { uri, blob, .. }] => {
                        verify_file(file, uri, &STANDARD.decode(blob)?)?
                    }
                    _ => bail!("Expected a single MCP skill file"),
                }
            }
        }
        Ok(())
    }
}

fn verify_file(file: &SkillResource, uri: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        uri == file.uri && file.verify(bytes).is_ok(),
        "MCP skill file {uri} does not match its manifest. Invoke the skill again."
    );
    Ok(())
}

pub(super) async fn load(
    client: &ManagedClient,
    timeout: Option<Duration>,
    server: &str,
    name: &str,
    uri: &str,
) -> Result<String> {
    let result = request(client, timeout, "skills/get", json!({"uri": uri})).await?;
    let skill = skills::selected(result, uri, name)?;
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
    skills::verify_frontmatter(&skill, text)?;
    let directory = uri
        .strip_suffix("SKILL.md")
        .context("Invalid MCP skill URI")?;
    match skill.resources {
        SkillResources::Files(files) => {
            for file in &files {
                ensure!(
                    file.uri.starts_with(directory)
                        && Url::parse(&file.uri)?.as_str().starts_with(directory),
                    "Invalid file in MCP skill manifest"
                );
            }
            let entry = files
                .iter()
                .find(|file| file.uri == uri)
                .context("Missing SKILL.md in MCP skill manifest")?;
            verify_file(entry, uri, text.as_bytes())?;
            client
                .tool_catalog
                .skill_files
                .0
                .write()
                .await
                .insert(directory.to_owned(), files);
        }
        SkillResources::Dynamic => {
            client
                .tool_catalog
                .skill_files
                .0
                .write()
                .await
                .remove(directory);
        }
        _ => bail!("Unknown MCP skill manifest format"),
    }
    Ok(skills::instructions(server, directory, text))
}
