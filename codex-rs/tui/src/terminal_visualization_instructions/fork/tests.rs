use super::*;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::input_text;
use pretty_assertions::assert_eq;

#[test]
fn ag_side_chat_preserves_terminal_guidance_once_when_returning_to_main() {
    let main = with_images(Some("Project rules"), /*ascii*/ true);
    for policy in [
        SideConversationPolicy::Temporary,
        SideConversationPolicy::Attached,
    ] {
        let side = policy.instructions(Some("Project rules"));
        let instructions = with_images(Some(&side), /*ascii*/ true);
        assert_eq!(instructions, policy.instructions(Some(&main)));
        assert_eq!(
            with_images(Some(&instructions), /*ascii*/ true),
            instructions
        );
        let mut item: ResponseItem = ResponseInputItem::Message {
            role: "developer".into(),
            phase: None,
            content: vec![input_text(instructions)],
        }
        .into();
        assert!(SideConversationPolicy::retain_for_main_chat(&mut item));
        let ResponseItem::Message { content, .. } = item else {
            panic!("expected developer instructions");
        };
        assert_eq!(content, vec![input_text(main.clone())]);
    }
}
