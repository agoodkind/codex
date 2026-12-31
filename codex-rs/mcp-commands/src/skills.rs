//! [ag] Compare a selected skill with its manifest before displaying its instructions.

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use rmcp::model::ListSkillsResult;
use rmcp::model::ServerResult;
use rmcp::model::Skill;
use serde_json::Value;
use serde_json::json;

fn user_invocable(skill: &Skill) -> bool {
    skill.frontmatter.extra.get("user-invocable") != Some(&Value::Bool(false))
}

pub(super) fn entries(
    server: &str,
    page: ListSkillsResult,
) -> Result<(Vec<Value>, Option<String>)> {
    let mut entries = Vec::new();
    for skill in page.skills {
        if !user_invocable(&skill) {
            continue;
        }
        skill.validate()?;
        entries.push(json!({
            "server": server, "name": skill.frontmatter.name, "description": skill.frontmatter.description,
            "skillUri": skill.uri, "arguments": []
        }));
    }
    Ok((entries, page.next_cursor))
}

pub fn selected(result: ServerResult, uri: &str, name: &str) -> Result<Skill> {
    let ServerResult::GetSkillResult(result) = result else {
        bail!("skills/get returned an unexpected response");
    };
    let skill = result.skill;
    ensure!(
        skill.uri == uri && skill.name() == name && user_invocable(&skill),
        "MCP skill selection changed. Select the skill again."
    );
    skill.validate()?;
    Ok(skill)
}

pub fn verify_frontmatter(skill: &Skill, text: &str) -> Result<()> {
    let normalized = text.replace("\r\n", "\n");
    let body = normalized
        .strip_prefix("---\n")
        .context("Missing MCP skill frontmatter")?;
    let (header, _) = body
        .split_once("\n---\n")
        .context("Incomplete MCP skill frontmatter")?;
    ensure!(
        serde_yaml::from_str::<Value>(header)? == serde_json::to_value(&skill.frontmatter)?,
        "MCP skill frontmatter does not match skills/get"
    );
    Ok(())
}

pub fn instructions(server: &str, directory: &str, text: &str) -> String {
    format!(
        "Read supporting files with read_mcp_resource on MCP server {server}, resolving relative references under {directory}.\n\n{text}"
    )
}
