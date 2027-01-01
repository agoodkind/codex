//! [ag] Match composer mentions against the active server catalog before loading instructions.

use crate::bottom_pane::MentionBinding;
use codex_app_server_protocol::McpCommand;
use codex_app_server_protocol::McpCommandResolveParams;
pub(crate) use codex_mcp_commands::mentions::command_label;
pub(crate) use codex_mcp_commands::mentions::mentions;
use std::collections::HashMap;

pub(crate) fn label(command: &McpCommand) -> String {
    command_label(&command.server, &command.name)
}

pub(crate) fn binding(command: &McpCommand) -> String {
    codex_mcp_commands::mentions::binding(
        &command.server,
        &command.name,
        command.skill_uri.as_deref(),
    )
}

pub(crate) fn requests(
    thread_id: &str,
    commands: &[McpCommand],
    text: &str,
    bindings: &[MentionBinding],
) -> Result<Vec<McpCommandResolveParams>, String> {
    let mut requests = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (name, remaining) in mentions(text) {
        let selected = bindings
            .iter()
            .find(|item| item.sigil == '$' && item.mention == name);
        if selected.is_some_and(|item| !crate::mention_codec::is_mcp_command_path(&item.path)) {
            continue;
        }
        let mut matches = commands.iter().filter(|command| {
            label(command) == name && selected.is_none_or(|item| item.path == binding(command))
        });
        let Some(command) = matches.next() else {
            if selected.is_some() {
                return Err(format!(
                    "MCP command {name} is unavailable. Reconnect its server or remove the mention."
                ));
            }
            continue;
        };
        if matches.next().is_some() {
            return Err(format!(
                "More than one MCP entry matches {name}. Select the entry from the $ picker."
            ));
        }
        if !seen.insert(binding(command)) {
            continue;
        }
        let mut arguments = HashMap::new();
        if !command.arguments.is_empty() {
            let tail = remaining.trim_start().lines().next().unwrap_or_default();
            let mut words = shlex::Shlex::new(tail);
            for parameter in &command.arguments {
                if let Some(value) = words.next() {
                    arguments.insert(parameter.name.clone(), value);
                } else if words.had_error {
                    return Err(format!("Close the quoted argument for {name}."));
                } else if parameter.required {
                    return Err(format!("Provide {} after ${name}.", parameter.name));
                }
            }
        }
        requests.push(McpCommandResolveParams {
            thread_id: thread_id.to_owned(),
            server: command.server.clone(),
            name: command.name.clone(),
            skill_uri: command.skill_uri.clone(),
            arguments,
        });
    }
    Ok(requests)
}
