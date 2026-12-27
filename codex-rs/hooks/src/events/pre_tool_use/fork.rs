use super::HookRunStatus;
use super::PreToolUseOutcome;
use super::PreToolUseRequest;

pub(super) fn with_command(
    request: &PreToolUseRequest,
    mut outcome: PreToolUseOutcome,
) -> PreToolUseOutcome {
    if request.tool_name == "Bash"
        && let Some(command) = request
            .tool_input
            .get("command")
            .and_then(|value| value.as_str())
    {
        for event in &mut outcome.hook_events {
            if event.run.status == HookRunStatus::Blocked {
                event.run.blocked_command = Some(command.to_owned());
            }
        }
    }
    outcome
}
