//! [ag] Match restored messages against the server queue and complete turns.

use std::collections::HashMap;
use std::collections::HashSet;

#[cfg(test)]
mod tests;

const RECOVERY_TRIGGER: &str = "daemon_recovery";

/// A withdrawal can only remove a requested user message from the active turn.
pub struct Withdrawal<'a> {
    client_ids: &'a [String],
}

impl<'a> Withdrawal<'a> {
    pub fn for_turn(active: &str, requested: &str, client_ids: &'a [String]) -> Option<Self> {
        (active == requested).then_some(Self { client_ids })
    }

    pub fn matches(&self, user_origin: bool, id: &str) -> bool {
        user_origin && self.client_ids.iter().any(|client| client == id)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AfterWithdrawal {
    Keep,
    ClearSteer,
    ClearSteerAndActivity,
}

pub fn after_withdrawal(
    removed: bool,
    has_user_input: impl FnOnce() -> bool,
    empty: bool,
) -> AfterWithdrawal {
    if !removed || has_user_input() {
        AfterWithdrawal::Keep
    } else if empty {
        AfterWithdrawal::ClearSteerAndActivity
    } else {
        AfterWithdrawal::ClearSteer
    }
}

/// A restored steer must identify the exact interrupted turn, even after repeated updates.
pub fn recovery_client_turn_id(trigger: Option<&str>, previous_turn_id: &str) -> Option<String> {
    (trigger == Some(RECOVERY_TRIGGER)).then(|| format!("{RECOVERY_TRIGGER}:{previous_turn_id}"))
}

#[derive(Debug, Default)]
pub struct LocalUpdateReceipts {
    pub confirmed: HashSet<String>,
    pub missing: HashSet<String>,
    pub continuations: HashMap<String, String>,
    pub retry_later: bool,
}

impl LocalUpdateReceipts {
    pub fn should_retry(&self) -> bool {
        self.retry_later && self.confirmed.is_empty() && self.missing.is_empty()
    }
}

#[derive(Default)]
struct Pages {
    seen: HashSet<String>,
}

impl Pages {
    fn advance(
        &mut self,
        cursor: Option<String>,
        error: &'static str,
    ) -> Result<Option<String>, &'static str> {
        if let Some(next) = &cursor
            && (next.is_empty() || !self.seen.insert(next.clone()))
        {
            return Err(error);
        }
        Ok(cursor)
    }
}

pub struct Queue<'a> {
    pending: &'a [(String, Option<String>)],
    wanted: HashSet<&'a str>,
    result: LocalUpdateReceipts,
    pages: Pages,
}

impl<'a> Queue<'a> {
    pub fn new(pending: &'a [(String, Option<String>)]) -> Self {
        let wanted = pending.iter().map(|(id, _)| id.as_str()).collect();
        Self {
            pending,
            wanted,
            result: LocalUpdateReceipts::default(),
            pages: Pages::default(),
        }
    }

    pub fn record(&mut self, id: String) {
        if self.wanted.contains(id.as_str()) {
            self.result.confirmed.insert(id);
        }
    }

    pub fn next_page(&mut self, cursor: Option<String>) -> Result<Option<String>, &'static str> {
        self.pages.advance(cursor, "Incomplete queue page")
    }

    pub fn all_confirmed(&self) -> bool {
        self.result.confirmed.len() == self.wanted.len()
    }

    pub fn into_receipts(self) -> LocalUpdateReceipts {
        self.result
    }

    pub fn history(self, status: ThreadState) -> History<'a> {
        let mut unseen = HashSet::new();
        let mut needs_idle = false;
        for (id, turn) in self.pending {
            if !self.result.confirmed.contains(id) {
                if let Some(turn) = turn {
                    unseen.insert(turn.as_str());
                } else {
                    needs_idle = true;
                }
            }
        }
        History {
            queue: self,
            pages: Pages::default(),
            status,
            unseen,
            needs_idle,
            running: HashSet::new(),
            ambiguous: HashSet::new(),
            latest: Vec::new(),
        }
    }
}

#[derive(PartialEq)]
pub enum ThreadState {
    Active,
    Idle,
    Other,
}

pub enum TurnState {
    Running,
    InterruptedByUpdate,
    Other,
}

pub struct Turn {
    pub id: String,
    pub root_turn_id: Option<String>,
    pub client_turn_id: Option<String>,
    pub state: TurnState,
}

// Repeated updates can share a root. The daemon records the exact source ID.
/// Match the newest turn to the exact update interruption that it continues.
pub fn active_continuation(latest: &[Turn]) -> Option<(&str, &str)> {
    let [active, interrupted] = latest else {
        return None;
    };
    let source = active
        .client_turn_id
        .as_deref()?
        .strip_prefix(RECOVERY_TRIGGER)?
        .strip_prefix(':')?;
    let root = active.root_turn_id.as_deref()?;
    (matches!(active.state, TurnState::Running)
        && !active.id.is_empty()
        && !source.is_empty()
        && !root.is_empty()
        && active.id != source
        && interrupted.id == source
        && interrupted.root_turn_id.as_deref() == Some(root)
        && matches!(interrupted.state, TurnState::InterruptedByUpdate))
    .then_some((source, active.id.as_str()))
}

pub struct History<'a> {
    queue: Queue<'a>,
    pages: Pages,
    status: ThreadState,
    unseen: HashSet<&'a str>,
    needs_idle: bool,
    ambiguous: HashSet<String>,
    running: HashSet<String>,
    latest: Vec<Turn>,
}

impl History<'_> {
    /// Supply full turns newest first. A missing client ID makes delivery ambiguous.
    pub fn record(&mut self, turn: Turn, messages: impl Iterator<Item = Option<String>>) {
        self.unseen.remove(turn.id.as_str());
        if matches!(turn.state, TurnState::Running) {
            self.running.insert(turn.id.clone());
        }
        for id in messages {
            match id {
                Some(id) if self.queue.wanted.contains(id.as_str()) => {
                    self.queue.result.confirmed.insert(id);
                }
                Some(id) if !id.is_empty() => {}
                _ => {
                    self.ambiguous.insert(turn.id.clone());
                }
            }
        }
        if self.latest.len() < 2 {
            self.latest.push(turn);
        }
    }

    /// A known turn only needs its own receipt. A new start can appear on any page.
    pub fn next_page(&mut self, cursor: Option<String>) -> Result<Option<String>, &'static str> {
        if !self.needs_more() {
            return Ok(None);
        }
        self.pages.advance(cursor, "Incomplete history page")
    }

    pub fn needs_more(&self) -> bool {
        !self.queue.all_confirmed()
            && (!self.unseen.is_empty()
                || (self.needs_idle && self.status == ThreadState::Idle && self.running.is_empty()))
    }

    pub fn finish(self) -> LocalUpdateReceipts {
        let Self {
            queue,
            status,
            unseen,
            running,
            ambiguous,
            latest,
            ..
        } = self;
        let Queue {
            pending,
            mut result,
            ..
        } = queue;
        let idle = status == ThreadState::Idle;
        let continuation = active_continuation(&latest).filter(|(_, active)| {
            status == ThreadState::Active && running.len() == 1 && !ambiguous.contains(*active)
        });
        for (id, turn) in pending {
            if id.is_empty() || result.confirmed.contains(id) {
                continue;
            }
            if let Some(turn) = turn {
                if ambiguous.contains(turn) {
                    continue;
                }
                if let Some((source, active)) = continuation
                    && turn == source
                {
                    result.continuations.insert(id.clone(), active.to_owned());
                    result.missing.insert(id.clone());
                    continue;
                }
                if unseen.contains(turn.as_str()) {
                    result.retry_later = true;
                    continue;
                }
            } else if !ambiguous.is_empty() {
                continue;
            }
            if idle && running.is_empty() {
                result.missing.insert(id.clone());
            } else {
                result.retry_later = true;
            }
        }
        result
    }
}
