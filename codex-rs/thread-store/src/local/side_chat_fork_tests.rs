use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_side_chat_fork_copies_the_transcript_across_compaction_at_the_original_cutoff() {
    let home = TempDir::new().expect("temp dir");
    let uuid = Uuid::from_u128(/*v*/ 1017);
    let id = ThreadId::from_string(&uuid.to_string()).expect("thread id");
    let items = [
        image_message("Before compaction", "data:image/png;base64,aW1hZ2U="),
        compacted("Summary", Some(Vec::new())),
        user_message("After compaction"),
    ];
    let mut stored = items.clone();
    stored[0] = store_image(home.path(), id, &items[0]).await;
    let path = write_ordinaled_paginated_rollout(home.path(), "2025-01-03T13-00-17", uuid, stored);
    let end = history_position(&path, id, /*end_ordinal_exclusive*/ 4);
    append_items(&path, [user_message("Later parent turn")]);
    let store = LocalThreadStore::new(test_config(home.path()), /*state_db*/ None);
    let copied = store
        .copy_fork_history(id, end)
        .await
        .expect("copy transcript");
    assert_eq!(
        serde_json::to_value(copied).expect("serialize copied transcript"),
        serde_json::to_value(items).expect("serialize original transcript")
    );
}
