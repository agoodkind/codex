use super::*;
use rmcp::model::GetPromptResult;
use rmcp::model::PromptMessage;
use rmcp::model::Role;

#[test]
fn ag_prompt_text_preserves_message_order_and_rejects_blank_instructions() -> Result<()> {
    let result = ServerResult::GetPromptResult(GetPromptResult::new(vec![
        PromptMessage::new_text(Role::Assistant, "Guide"),
        PromptMessage::new_text(Role::User, "Task"),
    ]));
    assert_eq!(prompt_text(result)?, "Guide\n\nTask");
    let blank = GetPromptResult::new(vec![PromptMessage::new_text(Role::User, " ")]);
    assert!(prompt_text(ServerResult::GetPromptResult(blank)).is_err());
    Ok(())
}
