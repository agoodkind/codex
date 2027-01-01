//! [ag] Fork additions to `token_usage`.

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
        codex_status_format::usage::provider_rows(
            foreground,
            tasks
                .iter()
                .map(|(name, entries)| (*name, entries.as_slice())),
            provider,
        )
    }
}
