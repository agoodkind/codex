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

mod discovery; // [ag]
pub use discovery::entries;
pub use discovery::list_methods;
pub use discovery::sort_entries;
use discovery::supports_skills;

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

mod prompt; // [ag]
pub use prompt::prompt_text;
