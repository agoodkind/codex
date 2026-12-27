use super::super::PreToolUseOutcome;
use super::super::fork;
use super::handler;
use super::parse_completed;
use super::request_for_tool_use;
use super::run_result;
use pretty_assertions::assert_eq;

#[test]
fn ag_only_blocked_shell_notifications_include_the_original_command() {
    let blocked = parse_completed(&handler(), run_result(Some(2), "", "policy denied"), None);
    let allowed = parse_completed(&handler(), run_result(Some(0), "", ""), None);
    let mut request = request_for_tool_use("call");
    let command = "printf 'one'\nprintf 'two'";
    request.tool_input = serde_json::json!({"command": command});
    let outcome = || PreToolUseOutcome {
        hook_events: vec![blocked.completed.clone(), allowed.completed.clone()],
        should_block: true,
        block_reason: blocked.data.block_reason.clone(),
        additional_contexts: Vec::new(),
        updated_input: None,
    };
    let result = fork::with_command(&request, outcome());
    assert_eq!(
        result.hook_events[0].run.blocked_command.as_deref(),
        Some(command)
    );
    assert_eq!(result.hook_events[1].run.blocked_command, None);
    assert_eq!(result.block_reason.as_deref(), Some("policy denied"));
    request.tool_name = "other".into();
    let result = fork::with_command(&request, outcome());
    assert_eq!(result.hook_events[0].run.blocked_command, None);
}
