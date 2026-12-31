//! [ag] Convert the title model's messages into history for the sample thread.

use codex_protocol::models::ResponseItem;
use codex_rollout::RolloutItem;

pub(super) fn recent_messages<'a>(
    mut items: impl Iterator<Item = &'a ResponseItem>,
) -> Vec<RolloutItem> {
    codex_title_history::recent_messages(&mut items, codex_core::parse_turn_item)
        .map(|message| RolloutItem::ResponseItem(message.into()))
        .collect()
}

#[cfg(test)]
#[path = "title_history_tests.rs"]
mod tests;
