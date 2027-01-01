//! [ag] Remove private side-chat context before copying its history.

use codex_context_fragments::SideConversationPolicy;
use codex_history::RolloutItem;

pub(super) fn sanitize_history(history: &mut Vec<RolloutItem>) {
    history.retain_mut(|item| match item {
        RolloutItem::SessionMeta(_) => false,
        RolloutItem::ResponseItem(response) => {
            SideConversationPolicy::retain_for_main_chat(&mut response.item)
        }
        RolloutItem::Compacted(checkpoint) => {
            if let Some(items) = &mut checkpoint.replacement_history {
                items.retain_mut(|response| {
                    SideConversationPolicy::retain_for_main_chat(&mut response.item)
                });
            }
            true
        }
        _ => true,
    });
}
