//! [ag] Normalize MCP command lists and select a prompt or skill for an invocation.

use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use rmcp::model::ContentBlock;
use rmcp::model::Prompt;
use rmcp::model::ResourceContents;
use rmcp::model::SKILLS_EXTENSION_ID;
use rmcp::model::ServerResult;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;

pub mod mentions;
pub mod skills;
#[cfg(test)]
mod tests;

fn supports_skills(capabilities: &Value) -> bool {
    capabilities["resources"].is_object()
        && capabilities["extensions"][SKILLS_EXTENSION_ID].is_object()
}

pub fn list_methods(capabilities: &Value) -> impl Iterator<Item = &'static str> {
    [
        (capabilities["prompts"].is_object(), "prompts/list"),
        (supports_skills(capabilities), "skills/list"),
    ]
    .into_iter()
    .filter_map(|(enabled, method)| enabled.then_some(method))
}

pub fn sort_entries(entries: &mut [Value]) {
    fn key(v: &Value) -> (Option<&str>, Option<&str>, Option<&str>) {
        (
            v["server"].as_str(),
            v["name"].as_str(),
            v["skillUri"].as_str(),
        )
    }
    entries.sort_by(|a, b| key(a).cmp(&key(b)));
}

pub fn entries(
    server: &str,
    method: &str,
    result: ServerResult,
) -> Result<(Vec<Value>, Option<String>)> {
    match result {
        ServerResult::ListPromptsResult(result) if method == "prompts/list" => Ok((
            result
                .prompts
                .into_iter()
                .map(|p| prompt_entry(server, p))
                .collect(),
            result.next_cursor,
        )),
        ServerResult::ListSkillsResult(result) if method == "skills/list" => {
            skills::entries(server, result)
        }
        _ => bail!("{method} returned an unexpected response"),
    }
}

pub enum Invocation<'a> {
    Skill(&'a str),
    Prompt(Value),
}

pub fn resolve<'a>(
    server: &str,
    capabilities: &Value,
    name: &str,
    skill_uri: Option<&'a str>,
    arguments: HashMap<String, String>,
) -> Result<Invocation<'a>> {
    if let Some(uri) = skill_uri {
        ensure!(
            supports_skills(capabilities),
            "{server} does not offer MCP skills"
        );
        Ok(Invocation::Skill(uri))
    } else {
        ensure!(
            capabilities["prompts"].is_object(),
            "{server} does not offer MCP prompts"
        );
        Ok(Invocation::Prompt(
            json!({"name": name, "arguments": arguments}),
        ))
    }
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

pub fn prompt_text(result: ServerResult) -> Result<String> {
    let ServerResult::GetPromptResult(prompt) = result else {
        bail!("prompts/get returned an unexpected response");
    };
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
