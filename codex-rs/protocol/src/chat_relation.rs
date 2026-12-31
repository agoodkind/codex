//! [ag] Chat relationships affect presentation only.
use crate::ThreadId;

pub fn relationship(
    sender: ThreadId,
    sender_parent: Option<ThreadId>,
    target: ThreadId,
    target_parent: Option<ThreadId>,
) -> (&'static str, &'static str) {
    if sender_parent == Some(target) {
        ("Side chat", "Main chat")
    } else if target_parent == Some(sender) {
        ("Main chat", "Side chat")
    } else {
        ("External chat", "External chat")
    }
}

pub fn split_source_chat(fields: &str) -> (Option<&'static str>, &str) {
    for label in ["Side chat", "Main chat", "External chat"] {
        if let Some(input) = fields.strip_prefix(&format!("<source_chat>{label}</source_chat>")) {
            return (Some(label), input.trim_start());
        }
    }
    (None, fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_only_direct_side_chat_relations_get_parent_labels() {
        let main = ThreadId::new();
        let side = ThreadId::new();
        let other = ThreadId::new();
        assert_eq!(
            relationship(main, None, side, Some(main)),
            ("Main chat", "Side chat")
        );
        assert_eq!(
            relationship(side, Some(main), main, None),
            ("Side chat", "Main chat")
        );
        assert_eq!(
            relationship(side, Some(main), other, None),
            ("External chat", "External chat")
        );
    }
}
