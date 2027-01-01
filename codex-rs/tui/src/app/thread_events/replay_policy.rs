use super::*;

pub(super) fn repeats_history(turns: &[Turn], notification: &ServerNotification) -> bool {
    let saved = |id: &str| turns.iter().rev().find(|turn| turn.id == id);
    // Rollout can truncate results. Only a terminal item for the same call
    // supersedes both the queued start and the live completion.
    let settled_mcp = |turn: &Turn, item_id: &str| {
        turn.item_payloads().any(|item| {
            matches!(item, ThreadItemPayload::McpToolCall { id, status, .. }
                if id == item_id && *status != McpToolCallStatus::InProgress)
        })
    };
    match notification {
        ServerNotification::TurnStarted(n) => saved(&n.turn.id).is_some(),
        ServerNotification::TurnCompleted(n) => saved(&n.turn.id).is_some_and(|turn| {
            turn.status != TurnStatus::InProgress && turn.status == n.turn.status
        }),
        ServerNotification::ItemStarted(n)
            if matches!(n.item.payload, ThreadItemPayload::McpToolCall { .. }) =>
        {
            saved(&n.turn_id).is_some_and(|turn| settled_mcp(turn, n.item.id()))
        }
        ServerNotification::ItemCompleted(n) => saved(&n.turn_id).is_some_and(|turn| {
            if matches!(n.item.payload, ThreadItemPayload::McpToolCall { .. }) {
                return settled_mcp(turn, n.item.id());
            }
            matches!(n.item.payload, ThreadItemPayload::UserMessage { .. })
                && turn.items.iter().any(|item| item.id() == n.item.id())
        }),
        _ => false,
    }
}
