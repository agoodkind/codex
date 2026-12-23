//! [ag] Fork additions to `token_usage`.

use super::*;

// [ag] Keep helper usage separate from the parent thread's cumulative totals.
#[derive(Debug, Clone, Default)]
pub(crate) struct BackgroundUsage {
    pub(super) limits:
        std::sync::Arc<std::sync::Mutex<Vec<codex_protocol::protocol::ProviderRateLimits>>>,
    pub(super) tasks: std::sync::Arc<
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
