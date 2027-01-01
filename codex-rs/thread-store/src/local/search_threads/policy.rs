use super::*;

pub(super) fn matches_source(
    params: &SearchThreadsParams,
    item: &codex_rollout::ThreadItem,
) -> bool {
    params.source_kinds.as_ref().is_none_or(|kinds| {
        kinds.iter().any(|kind| {
            kind.matches(
                item.source
                    .as_ref()
                    .unwrap_or(&codex_protocol::protocol::SessionSource::Unknown),
            )
        })
    })
}

pub(super) fn cursor_from_thread_search_item(
    item: &ThreadSearchItem,
    sort_key: ThreadSortKey,
) -> Option<codex_rollout::Cursor> {
    let timestamp = match sort_key {
        ThreadSortKey::CreatedAt => item.item.created_at.as_deref()?,
        ThreadSortKey::UpdatedAt => item
            .item
            .updated_at
            .as_deref()
            .or(item.item.created_at.as_deref())?,
        ThreadSortKey::RecencyAt => item
            .item
            .recency_at
            .as_deref()
            .or(item.item.updated_at.as_deref())
            .or(item.item.created_at.as_deref())?,
        ThreadSortKey::SectionPosition => return None,
    };
    parse_cursor(&format!("{timestamp}|{}", item.item.thread_id?))
}
