//! [ag] Choose which CLI to start after an update and when to retry a failed launch.

use std::time::Duration;
use std::time::Instant;

#[cfg(test)]
mod tests;

pub enum Reopened<T, E> {
    Candidate(T),
    Previous(T, E),
}

#[derive(Debug)]
pub struct ReopenFailures<E> {
    pub candidate: E,
    pub previous: E,
}

// [ag] The configuration can change while the terminal switches versions. Try the
// replacement again before closing a chat that the previous CLI cannot reopen.
pub fn reopen<T, E>(
    mut candidate: impl FnMut() -> Result<T, E>,
    previous: impl FnOnce() -> Result<T, E>,
) -> Result<Reopened<T, E>, ReopenFailures<E>> {
    let first = match candidate() {
        Ok(started) => return Ok(Reopened::Candidate(started)),
        Err(error) => error,
    };
    let previous = match previous() {
        Ok(started) => return Ok(Reopened::Previous(started, first)),
        Err(error) => error,
    };
    match candidate() {
        Ok(started) => Ok(Reopened::Candidate(started)),
        Err(candidate) => Err(ReopenFailures {
            candidate,
            previous,
        }),
    }
}

/// Retry a failed start once if the daemon replaced its socket during the attempt.
pub fn retry_after_change<T, E, Id: Eq>(
    identity: impl Fn() -> std::io::Result<Id>,
    mut start: impl FnMut() -> Result<T, E>,
    retrying: impl FnOnce(&E),
) -> Result<T, E>
where
    E: From<std::io::Error>,
{
    let before = identity()?;
    match start() {
        Err(error) if identity().is_ok_and(|after| after != before) => {
            retrying(&error);
            start()
        }
        result => result,
    }
}

/// A package identity includes its file stamp on systems that replace a CLI in place.
pub struct Selection<Id> {
    inspected: Option<(Id, String)>,
    retry_at: Option<Instant>,
}

impl<Id> Default for Selection<Id> {
    fn default() -> Self {
        Self {
            inspected: None,
            retry_at: None,
        }
    }
}

impl<Id: Eq> Selection<Id> {
    pub fn version(&self) -> Option<&str> {
        self.inspected.as_ref().map(|(_, version)| version.as_str())
    }

    /// A version read can fail transiently. Cache the identity only after that read succeeds.
    pub fn inspect<E>(
        &mut self,
        candidate: Id,
        now: Instant,
        read_version: impl FnOnce() -> Result<String, E>,
        is_current: impl FnOnce(&str) -> bool,
        verify: impl FnOnce() -> Result<(), E>,
        retry_after: impl FnOnce(&E) -> Option<Duration>,
    ) -> Result<bool, E> {
        if let Some((prior, _)) = &self.inspected
            && *prior == candidate
            && self.retry_at.is_none_or(|deadline| now < deadline)
        {
            return Ok(false);
        }
        let version = read_version()?;
        let current = is_current(&version);
        self.inspected = Some((candidate, version));
        self.retry_at = None;
        if current {
            return Ok(false);
        }
        if let Err(error) = verify() {
            self.retry_at = retry_after(&error).map(|delay| now + delay);
            return Err(error);
        }
        Ok(true)
    }
}

/// A project can reject a valid replacement. Keep it selected for other projects.
pub fn should_roll_back(selection_restored: bool, config_rejected: impl FnOnce() -> bool) -> bool {
    !selection_restored && !config_rejected()
}
