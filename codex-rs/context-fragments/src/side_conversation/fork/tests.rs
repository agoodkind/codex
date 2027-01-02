use super::MESSAGING;
use super::SideConversationPolicy;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::input_text;
use pretty_assertions::assert_eq;

#[test]
fn ag_main_chat_preserves_custom_instructions_across_side_policy_versions() {
    let custom = "Use concise replies.";
    for policy in [
        SideConversationPolicy::Attached,
        SideConversationPolicy::Temporary,
    ] {
        let current = policy.instructions(Some(custom));
        let previous = current.strip_suffix(MESSAGING).expect("messaging policy");
        let old = super::previous(&current);
        for instructions in [
            current.as_str(),
            previous,
            &old,
            old.strip_suffix(MESSAGING).unwrap(),
        ] {
            let mut item: ResponseItem = ResponseInputItem::Message {
                role: "developer".into(),
                content: vec![input_text(instructions)],
                phase: None,
            }
            .into();
            assert!(SideConversationPolicy::retain_for_main_chat(&mut item));
            let ResponseItem::Message { content, .. } = item else {
                panic!("expected developer instructions");
            };
            assert_eq!(content, vec![input_text(custom)]);
        }
    }
}
