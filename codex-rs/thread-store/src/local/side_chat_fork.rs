//! [ag] Reconstruct a standalone transcript from the source chat and its ancestors.

use super::LocalThreadStore;
use super::hydrate_segments;
use super::scan_lineage_with_policy;
use codex_protocol::ThreadId;
use codex_protocol::protocol::HistoryPosition;
use codex_rollout::RolloutItem;

impl LocalThreadStore {
    /// Copy every turn up to the original fork, including messages before compaction.
    pub fn copy_fork_history(
        &self,
        source: ThreadId,
        end: HistoryPosition,
    ) -> crate::ThreadStoreFuture<'_, Vec<RolloutItem>> {
        Box::pin(async move {
            self.resolve_rollout_lineage(source, None)
                .await?
                .read_with_fallback(self, |lineage| async move {
                    let lineage = lineage.truncate_at(end).await?;
                    let reads = lineage.reads.clone();
                    let (mut items, segments) = scan_lineage_with_policy(
                        lineage,
                        Vec::new(),
                        |items, item| {
                            items.push(item);
                            false
                        },
                        /*require_complete*/ true,
                    )
                    .await?;
                    items.reverse();
                    hydrate_segments(self.config.codex_home.as_path(), &reads, items, segments)
                        .await
                })
                .await
        })
    }
}
