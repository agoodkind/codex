use super::*;

pub fn upgrade_summary(bytes: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Outcome {
        Completed,
        Reconciled,
        Restored,
        LaunchFailed,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Summary {
        previous: String,
        target: String,
        outcome: Outcome,
        elapsed_ms: u64,
        transferred: Option<u64>,
        interrupted: Option<u64>,
        forced: Option<bool>,
    }

    fn version(name: &str) -> Result<&str> {
        let version = name
            .strip_suffix("-aarch64-apple-darwin")
            .or_else(|| name.strip_suffix("-x86_64-unknown-linux-musl"))
            .or_else(|| name.strip_suffix("-aarch64-unknown-linux-musl"))
            .or_else(|| name.strip_suffix("-x86_64-pc-windows-msvc"))
            .or_else(|| name.strip_suffix("-aarch64-pc-windows-msvc"))
            .unwrap_or(name);
        release_version(version).context("Invalid daemon release version")?;
        Ok(version)
    }

    let summary: Summary = serde_json::from_slice(bytes).context("Invalid daemon update record")?;
    let previous = version(&summary.previous)?;
    let target = version(&summary.target)?;
    let mut message = match summary.outcome {
        Outcome::Completed => format!("Updated from {previous} to {target}"),
        Outcome::Reconciled => format!("Recovered the update from {previous} to {target}"),
        Outcome::Restored => format!("Restored {previous} after {target} failed"),
        Outcome::LaunchFailed => format!("Could not start {target}"),
    };
    message.push_str(&format!(" · {} ms", summary.elapsed_ms));
    if summary.forced == Some(true) {
        message.push_str(" · Forced shutdown of the previous server");
    }
    for (count, action) in [
        (summary.transferred, "transferred"),
        (summary.interrupted, "interrupted"),
    ] {
        if let Some(count) = count {
            let noun = if count == 1 { "chat" } else { "chats" };
            message.push_str(&format!(" · {count} {noun} {action}"));
        }
    }
    Ok(message)
}
