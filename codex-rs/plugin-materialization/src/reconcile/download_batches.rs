const MAX_BATCH_BYTES: u64 = 16 * 1024 * 1024;

pub(super) struct BatchBudget {
    remaining: u64,
}

impl Default for BatchBudget {
    fn default() -> Self {
        Self {
            remaining: MAX_BATCH_BYTES,
        }
    }
}

impl BatchBudget {
    pub(super) fn accepts(
        &self,
        empty: bool,
        size: Option<u64>,
        duplicate: impl FnOnce() -> bool,
    ) -> bool {
        empty || (size.is_some_and(|bytes| bytes <= self.remaining) && !duplicate())
    }

    pub(super) fn record(&mut self, size: Option<u64>) {
        self.remaining = self
            .remaining
            .saturating_sub(size.unwrap_or(MAX_BATCH_BYTES));
    }
}
