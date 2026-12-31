use super::DeliveredPromptCell;
use uuid::Uuid;

pub(super) fn message(source: &str, prompt: &str) -> Option<DeliveredPromptCell> {
    let session = Uuid::parse_str(source.strip_prefix("claude-")?).ok()?;
    let (context, text) = prompt.split_once("\n\n")?;
    let (name, _) = context
        .strip_prefix("Message from Claude Code (")?
        .rsplit_once(&format!(", sessionId {session})."))?;
    Some(DeliveredPromptCell {
        message_id: None,
        heading: format!("Message from Claude Code · {name}"),
        markdown: text.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_claude_history_shows_the_sender_and_original_text() {
        let id = Uuid::now_v7();
        let prompt = format!(
            "Message from Claude Code (willow, sessionId {id}). Peer context.\n\nTest passed."
        );
        let cell = DeliveredPromptCell::new(&format!("claude-{id}"), prompt.clone());
        assert_eq!(cell.heading, "Message from Claude Code · willow");
        assert_eq!(cell.markdown, "Test passed.");
        let local = DeliveredPromptCell::new(&id.to_string(), prompt.clone());
        assert_eq!(local.markdown, prompt);
    }
}
