//! [ag] Match composer mentions against the active server catalog before loading instructions.

use crate::bottom_pane::MentionBinding;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use codex_app_server_protocol::McpCommand;
use codex_app_server_protocol::McpCommandResolveParams;
use std::collections::HashMap;

pub(crate) fn label(command: &McpCommand) -> String {
    command_label(&command.server, &command.name)
}

pub(crate) fn command_label(server: &str, name: &str) -> String {
    let segment = |name: &str| {
        name.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                    ch
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    format!("{}:{}", segment(server), segment(name))
}

// Preserve the exact target across history recall, even when two entries share a display name.
pub(crate) fn binding(command: &McpCommand) -> String {
    let encode = |value: &str| URL_SAFE_NO_PAD.encode(value);
    format!(
        "mcp-command://{}/{}/{}",
        encode(&command.server),
        encode(&command.name),
        command.skill_uri.as_deref().map(encode).unwrap_or_default()
    )
}

pub(crate) fn mentions(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.match_indices('$').filter_map(move |(index, _)| {
        if index != 0
            && text[..index].ends_with(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '\\')
        {
            return None;
        }
        let rest = &text[index + 1..];
        let end = rest
            .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '-' | ':'))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        name.contains(':').then_some((name, &rest[end..]))
    })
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
