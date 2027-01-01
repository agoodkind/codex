//! [ag] Select recent exchanges to retain and decide when compaction can retry or reuse work.

use std::collections::HashSet;
use std::hash::Hash;

mod window;

pub use window::WindowLimits;

#[cfg(test)]
mod tests;

const FULL_PERCENT: u8 = 100;

pub fn valid_percent(value: u8) -> bool {
    value < FULL_PERCENT
}

fn parse_percent(digits: &str) -> Option<u8> {
    digits
        .parse::<u8>()
        .ok()
        .filter(|value| valid_percent(*value))
}

/// Settings accept a number with or without a percent sign.
pub fn settings_percentage(raw: &str) -> Option<u8> {
    let raw = raw.trim();
    parse_percent(raw.strip_suffix('%').unwrap_or(raw))
}

/// The command requires an explicit percent sign. Zero overrides the saved setting for one turn.
pub fn parse_compact_keep_percent(args: &str) -> Option<u8> {
    let mut words = args.split_whitespace();
    let (Some("--keep"), Some(value), None) = (words.next(), words.next(), words.next()) else {
        return None;
    };
    let digits = value.strip_suffix('%')?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    parse_percent(digits)
}

pub enum Exchange<Key> {
    Call(Key),
    Output(Key),
    Other,
}

/// Keep each tool call and its result together even when parallel tools finish out of order.
pub fn complete_exchange_boundary<Key: Eq + Hash>(
    items: impl ExactSizeIterator<Item = Exchange<Key>>,
    cut: usize,
) -> usize {
    let len = items.len();
    let mut calls = HashSet::new();
    for (index, item) in items.enumerate() {
        match item {
            Exchange::Call(key) => {
                calls.insert(key);
            }
            Exchange::Output(key) => {
                calls.remove(&key);
            }
            Exchange::Other => {}
        }
        if index + 1 >= cut && calls.is_empty() {
            return index + 1;
        }
    }
    len
}

/// Keep a contiguous suffix within the target. A prior checkpoint always stays in the prefix.
pub fn suffix_boundary(
    keep_percent: u8,
    costs: &[i128],
    is_checkpoint: impl Fn(usize) -> bool,
    complete_exchange: impl FnOnce(usize) -> usize,
) -> Option<usize> {
    if keep_percent == 0 {
        return None;
    }
    let mut remaining =
        costs.iter().sum::<i128>() * i128::from(keep_percent) / i128::from(FULL_PERCENT);
    let mut cut = costs.len();
    for (index, cost) in costs.iter().enumerate().rev() {
        if is_checkpoint(index) || *cost > remaining {
            break;
        }
        remaining -= cost;
        if *cost > 0 {
            cut = index;
        }
    }
    let cut = complete_exchange(cut);
    (cut < costs.len() && costs[cut..].iter().any(|cost| *cost > 0)).then_some(cut)
}

#[derive(PartialEq, Eq)]
pub struct BackgroundSettings {
    pub keep_percent: u8,
    pub provider_id: String,
}

impl BackgroundSettings {
    pub fn matches(&self, provider_id: &str, keep_percent: impl FnOnce() -> u8) -> bool {
        self.provider_id == provider_id && self.keep_percent == keep_percent()
    }
}

pub enum Attempt {
    Background,
    Foreground,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Retry {
    Foreground,
    Reduced(u8),
    ConversationChanged,
}

pub struct Retention {
    keep_percent: u8,
    limit: Option<i64>,
    over_limit: bool,
    reduced: bool,
}

impl Retention {
    pub fn new(keep_percent: u8, context_window: Option<i64>, total_limit: Option<i64>) -> Self {
        Self {
            keep_percent,
            limit: context_window.into_iter().chain(total_limit).min(),
            over_limit: false,
            reduced: false,
        }
    }

    pub fn keep_percent(&self) -> u8 {
        self.keep_percent
    }

    pub fn fits(&mut self, estimate: impl FnOnce() -> i64) -> bool {
        self.over_limit =
            self.keep_percent != 0 && self.limit.is_some_and(|limit| estimate() >= limit);
        !self.over_limit
    }

    /// A stale background result can fall back to a fresh request. A stale foreground result stops.
    pub fn after_rejection(&mut self, attempt: Attempt) -> Retry {
        if !self.over_limit {
            return match attempt {
                Attempt::Background => Retry::Foreground,
                Attempt::Foreground => Retry::ConversationChanged,
            };
        }
        // Retry once with half the suffix, then use ordinary compaction.
        self.keep_percent = if self.reduced {
            0
        } else {
            self.keep_percent / 2
        };
        self.reduced = true;
        self.over_limit = false;
        Retry::Reduced(self.keep_percent)
    }
}

/// The caller decides whether a declined prepared result needs a foreground request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionFallback {
    Foreground,
    /// Reserve the incoming text when checking the installed history.
    BeforeInput(i64),
    Skip,
}

pub fn before_sampling(
    pending_tokens: i64,
    pending_input_reaches_limit: impl FnOnce() -> bool,
    recorded_usage_reaches_limit: bool,
    synchronous_submit_hook: impl FnOnce() -> bool,
) -> CompactionFallback {
    if pending_tokens > 0 && pending_input_reaches_limit() && !synchronous_submit_hook() {
        CompactionFallback::BeforeInput(pending_tokens)
    } else if recorded_usage_reaches_limit {
        CompactionFallback::Foreground
    } else {
        CompactionFallback::Skip
    }
}

/// Returns true only when both turns declare compaction compatibility hashes and they differ.
/// A missing hash does not provide enough information to trigger compaction.
pub fn comp_hash_changed(previous: Option<&str>, current: Option<&str>) -> bool {
    previous
        .zip(current)
        .is_some_and(|(previous, current)| previous != current)
}

pub fn requires_downshift(
    model_changed: bool,
    previous_window: i64,
    current_window: i64,
    active_tokens: i64,
    total_limit: Option<i64>,
) -> bool {
    model_changed
        && previous_window > current_window
        && (active_tokens >= current_window
            || total_limit.is_some_and(|limit| active_tokens > limit))
}

#[derive(Debug)]
pub enum PendingInputPolicy {
    Ignore,
    FullWindowOnly,
    FullWindowAndScope { buffered_limit: i64 },
}

impl PendingInputPolicy {
    pub fn reaches_limit(
        &self,
        active_context_tokens: i64,
        full_context_window_limit: Option<i64>,
        scope_tokens: i64,
        scope_limit: Option<i64>,
        pending_tokens: i64,
        already_compacted: bool,
    ) -> bool {
        let full_window_reached = full_context_window_limit
            .is_some_and(|limit| active_context_tokens.saturating_add(pending_tokens) >= limit);
        match self {
            Self::Ignore => false,
            Self::FullWindowOnly => full_window_reached,
            Self::FullWindowAndScope { buffered_limit } => {
                // A second summary cannot make the pending text itself smaller.
                let skip_scope =
                    already_compacted && scope_limit.is_some_and(|limit| pending_tokens >= limit);
                full_window_reached
                    || (!skip_scope
                        && scope_tokens.saturating_add(pending_tokens) >= *buffered_limit)
            }
        }
    }
}
