//! [ag] Calculate effective context limits and determine when usage requires compaction.

pub struct WindowLimits {
    pub full_context_window_limit: Option<i64>,
    pub base_window_tokens_remaining: Option<i64>,
    pub buffered_auto_compact_limit: Option<i64>,
    pub full_context_window_limit_reached: bool,
    pub token_limit_reached: bool,
    pub turn_end_compaction_threshold_reached: bool,
}

impl WindowLimits {
    pub fn calculate(
        active_context_tokens: i64,
        context_window: Option<i64>,
        effective_percent: i64,
        auto_compact_scope_tokens: i64,
        auto_compact_scope_limit: Option<i64>,
        auto_compact_fallback_buffer_tokens: i64,
        post_turn_percent: u8,
    ) -> Self {
        // The model's full context window is a hard cap, independent of the auto-compaction scope.
        let full_context_window_limit = context_window
            .map(|context_window| context_window.saturating_mul(effective_percent) / 100);

        // Report remaining tokens against the base (unbuffered) window, capped by the full context.
        let base_window_tokens_remaining = [
            tokens_remaining(auto_compact_scope_limit, auto_compact_scope_tokens),
            tokens_remaining(full_context_window_limit, active_context_tokens),
        ]
        .into_iter()
        .flatten()
        .min();

        // Only reserve the fallback buffer when there is a fallback prompt to use it.
        let buffered_auto_compact_limit = auto_compact_scope_limit
            .map(|limit| limit.saturating_add(auto_compact_fallback_buffer_tokens));

        // Force compaction once the buffered window or the model's full context window is reached.
        let full_context_window_limit_reached =
            full_context_window_limit.is_some_and(|limit| active_context_tokens >= limit);
        let token_limit_reached = buffered_auto_compact_limit
            .is_some_and(|limit| auto_compact_scope_tokens >= limit)
            || full_context_window_limit_reached;
        let turn_end_compaction_threshold_reached = post_turn_percent > 0
            && (token_limit_reached
                || full_context_window_limit.is_some_and(|limit| {
                    i128::from(active_context_tokens) * 100
                        >= i128::from(limit) * i128::from(post_turn_percent)
                }));

        Self {
            full_context_window_limit,
            base_window_tokens_remaining,
            buffered_auto_compact_limit,
            full_context_window_limit_reached,
            token_limit_reached,
            turn_end_compaction_threshold_reached,
        }
    }
}

fn tokens_remaining(limit: Option<i64>, used: i64) -> Option<i64> {
    limit.map(|limit| limit.saturating_sub(used).max(0))
}
