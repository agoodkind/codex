//! [ag] Separate verified retries from messages that need a receipt or manual review.

use crate::Source;
use std::collections::HashMap;
use std::collections::HashSet;

pub fn trackable(id: &str) -> bool {
    !id.is_empty() && !id.starts_with("offline-")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resolution {
    Keep,
    Review(String),
    RetryLiteral {
        client_id: String,
        continuation: Option<String>,
    },
}

pub struct Recovery<'a> {
    pub tracked: &'a mut HashSet<String>,
    pub missing: &'a HashSet<String>,
    pub continuations: &'a HashMap<String, String>,
    pub retry_later: bool,
}

impl Recovery<'_> {
    pub fn reconcile(&mut self, source: Source, id: &str, legacy_steer: bool) -> Resolution {
        if matches!(source, Source::QuestionAnswer | Source::SafetyRecourse) {
            return Resolution::Keep;
        }
        if !legacy_steer
            && self.missing.contains(id)
            && let Some(client_id) = self.tracked.take(id)
        {
            // The original submission already resolved shell and slash commands.
            return Resolution::RetryLiteral {
                client_id,
                continuation: self.continuations.get(id).cloned(),
            };
        }
        if !self.retry_later && self.tracked.contains(id) {
            return Resolution::Review(id.to_owned());
        }
        Resolution::Keep
    }
}

pub struct Continuation<'a> {
    pub target: Option<&'a str>,
    pub preparing_images: bool,
    pub pending_start: bool,
    pub rejected_steers: bool,
    pub reviewing: bool,
}

impl Continuation<'_> {
    pub fn can_steer(&self, retiring: impl FnOnce() -> bool, active_turn: Option<&str>) -> bool {
        self.target.is_some()
            && self.target == active_turn
            && !self.preparing_images
            && !self.pending_start
            && !self.rejected_steers
            && !self.reviewing
            && !retiring()
    }
}

#[cfg(test)]
mod tests;
