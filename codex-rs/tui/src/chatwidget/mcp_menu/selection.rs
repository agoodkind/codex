use super::Action;
use super::Server;
use super::Status;
use super::Target;

pub(super) fn needs_attention(status: Option<Status>) -> bool {
    matches!(
        status,
        Some(Status::Failed | Status::AuthenticationRequired | Status::Cancelled)
    )
}

pub(super) fn targets(rows: &[Server], action: Action, name: &str) -> Result<Vec<Target>, String> {
    let all = name == "all";
    let targets: Vec<_> = rows
        .iter()
        .filter(|row| {
            if !all {
                return row.target.name == name;
            }
            match action {
                Action::Reconnect | Action::ReconnectLoaded => {
                    row.enabled && needs_attention(row.status) && !row.enterprise
                }
                Action::EnableProject => !row.enabled && row.restriction.is_none(),
                Action::DisableProject => row.enabled && row.restriction.is_none(),
                _ => false,
            }
        })
        .map(|row| row.target.clone())
        .collect();
    if targets.is_empty() {
        return Err(if all {
            "There are no matching servers.".into()
        } else {
            format!("Unknown MCP server {name}. Open /mcp to choose a server.")
        });
    }
    if !all && targets.len() != 1 {
        return Err(format!(
            "Multiple servers use {name}. Select the environment in /mcp."
        ));
    }
    Ok(targets)
}

#[cfg(test)]
mod tests;
