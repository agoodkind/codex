//! TUI token usage models and display formatting.

use std::fmt;

use codex_protocol::num_format::format_with_separators;
use serde::Deserialize;
use serde::Serialize;

const BASELINE_TOKENS: i64 = 12000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    #[serde(default)]
    pub cache_write_input_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_output_tokens: i64,
    pub total_tokens: i64,
}

impl From<codex_app_server_protocol::TokenUsageBreakdown> for TokenUsage {
    fn from(usage: codex_app_server_protocol::TokenUsageBreakdown) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            cached_input_tokens: usage.cached_input_tokens,
            cache_write_input_tokens: usage.cache_write_input_tokens,
            output_tokens: usage.output_tokens,
            reasoning_output_tokens: usage.reasoning_output_tokens,
            total_tokens: usage.total_tokens,
        }
    }
}

impl TokenUsage {
    pub fn is_zero(&self) -> bool {
        self.total_tokens == 0
    }

    pub(crate) fn cached_input(&self) -> i64 {
        self.cached_input_tokens.max(0)
    }

    pub(crate) fn non_cached_input(&self) -> i64 {
        (self.input_tokens - self.cached_input()).max(0)
    }

    pub(crate) fn blended_total(&self) -> i64 {
        (self.non_cached_input() + self.output_tokens.max(0)).max(0)
    }

    /// Returns the raw `total_tokens` value. For `last_token_usage`, this is the latest active
    /// context size; for `total_token_usage`, this is the accumulated session total.
    pub(crate) fn tokens_in_context_window(&self) -> i64 {
        self.total_tokens
    }

    pub(crate) fn percent_of_context_window_remaining(&self, context_window: i64) -> i64 {
        if context_window <= BASELINE_TOKENS {
            return 0;
        }
        let effective_window = context_window - BASELINE_TOKENS;
        let used = (self.tokens_in_context_window() - BASELINE_TOKENS).max(0);
        let remaining = (effective_window - used).max(0);
        ((remaining as f64 / effective_window as f64) * 100.0)
            .clamp(0.0, 100.0)
            .round() as i64
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TokenUsageInfo {
    pub(crate) total_token_usage: TokenUsage,
    pub(crate) last_token_usage: TokenUsage,
    pub(crate) model_context_window: Option<i64>,
}

// [ag] Keep helper usage separate from the parent thread's cumulative totals.
#[derive(Debug, Clone, Default)]
pub(crate) struct BackgroundUsage {
    limits: std::sync::Arc<std::sync::Mutex<Vec<codex_protocol::protocol::ProviderRateLimits>>>,
    tasks: std::sync::Arc<
        std::sync::Mutex<
            std::collections::BTreeMap<
                &'static str,
                Vec<codex_protocol::protocol::ModelTokenUsage>,
            >,
        >,
    >,
}

impl BackgroundUsage {
    pub(crate) fn record_limits(&self, limits: codex_protocol::protocol::ProviderRateLimits) {
        self.limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(limits);
    }

    pub(crate) fn take_limits(&self) -> Vec<codex_protocol::protocol::ProviderRateLimits> {
        std::mem::take(
            &mut *self
                .limits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
    pub(crate) fn record(
        &self,
        task: &'static str,
        usage: codex_protocol::protocol::ModelTokenUsage,
    ) {
        let mut tasks = self
            .tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        usage.accumulate(tasks.entry(task).or_default());
    }

    pub(crate) fn rows(
        &self,
        foreground: &[codex_protocol::protocol::ModelTokenUsage],
    ) -> Vec<(&'static str, String)> {
        self.provider_rows(foreground, None)
    }

    pub(crate) fn provider_rows(
        &self,
        foreground: &[codex_protocol::protocol::ModelTokenUsage],
        provider: Option<&str>,
    ) -> Vec<(&'static str, String)> {
        let tasks = self
            .tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut rows = Vec::new();
        let number = |v: Option<i64>| {
            v.map(format_with_separators)
                .unwrap_or_else(|| "unknown".into())
        };
        for (task, usage) in std::iter::once(("Chat", foreground)).chain(
            tasks
                .iter()
                .map(|(name, entries)| (*name, entries.as_slice())),
        ) {
            for u in usage {
                if provider.is_some_and(|id| id != u.provider) {
                    continue;
                }
                let rate = u
                    .cached_input_tokens
                    .filter(|_| u.input_tokens > 0)
                    .map(|cached| format!("{:.1}%", 100.0 * cached as f64 / u.input_tokens as f64))
                    .unwrap_or_else(|| "unknown".into());
                rows.push((task, format!("{} · {}", u.provider, u.model)));
                rows.push((
                    "Tokens".into(),
                    format!(
                        "{} input · {} output · {} total",
                        number(Some(u.input_tokens)),
                        number(Some(u.output_tokens)),
                        number(Some(u.total_tokens))
                    ),
                ));
                rows.push((
                    "Cache".into(),
                    format!(
                        "{} read · {} written · {} hit",
                        number(u.cached_input_tokens),
                        number(u.cache_write_input_tokens),
                        rate
                    ),
                ));
                rows.push(("Reasoning".into(), number(u.reasoning_output_tokens)));
            }
        }
        rows
    }
}

#[test]
fn ag_usage_aggregates_cached_inputs_by_provider_and_task() {
    use codex_protocol::protocol::ModelTokenUsage;

    let background = BackgroundUsage::default();
    let first = ModelTokenUsage {
        provider: "work".into(),
        model: "same".into(),
        input_tokens: 100,
        cached_input_tokens: Some(80),
        cache_write_input_tokens: None,
        output_tokens: 20,
        reasoning_output_tokens: Some(7),
        total_tokens: 120,
    };
    let second = ModelTokenUsage {
        input_tokens: 300,
        cached_input_tokens: Some(0),
        total_tokens: 320,
        ..first.clone()
    };
    background.record("Suggestions", first.clone());
    background.record("Suggestions", second);
    background.record("Titles", first.clone());
    let rows = background.rows(&[ModelTokenUsage {
        provider: "personal".into(),
        ..first
    }]);
    assert_eq!(rows[0], ("Chat", "personal · same".into()));
    assert_eq!(rows[4], ("Suggestions", "work · same".into()));
    assert_eq!(rows[5].1, "400 input · 40 output · 440 total");
    assert_eq!(rows[6].1, "80 read · unknown written · 20.0% hit");
    assert_eq!(rows[7].1, "14");
    assert_eq!(rows[8].0, "Titles");
    assert_eq!(rows[10].1, "80 read · unknown written · 80.0% hit");
}

impl fmt::Display for TokenUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Token usage: total={} input={}{} output={}{}",
            format_with_separators(self.blended_total()),
            format_with_separators(self.non_cached_input()),
            if self.cached_input() > 0 {
                format!(
                    " (+ {} cached)",
                    format_with_separators(self.cached_input())
                )
            } else {
                String::new()
            },
            format_with_separators(self.output_tokens),
            if self.reasoning_output_tokens > 0 {
                format!(
                    " (reasoning {})",
                    format_with_separators(self.reasoning_output_tokens)
                )
            } else {
                String::new()
            }
        )
    }
}
