use super::*;

impl SideConversationPolicy {
    /// [ag] Remove only the instructions that Codex added for the side conversation.
    pub fn retain_for_main_chat(item: &mut ResponseItem) -> bool {
        let ResponseItem::Message { role, content, .. } = item else {
            return true;
        };
        if role == "user" {
            return !matches!(content.as_slice(), [ContentItem::InputText { text }]
                if text.strip_prefix(SIDE_BOUNDARY_TITLE).and_then(|s| s.strip_prefix("\n\n")) == Some(SIDE_BOUNDARY_PROMPT));
        }
        if role != "developer" {
            return true;
        }
        if matches!(content.as_slice(), [ContentItem::InputText { text }] if Self::matches_text(text))
        {
            return false;
        }
        for part in content.iter_mut() {
            if let ContentItem::InputText { text } = part
                && text.contains(SIDE_DEVELOPER_INSTRUCTIONS)
            {
                for policy in [Self::Temporary, Self::Attached] {
                    let instructions = policy.instructions(None);
                    if let Some(prefix) = fork::strip_policy(text, &instructions) {
                        text.truncate(prefix.trim_end().len());
                        break;
                    }
                }
            }
        }
        !content
            .iter()
            .all(|part| matches!(part, ContentItem::InputText { text } if text.is_empty()))
    }
}
