use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use codex_app_server_transport::daemon_recovery::UpgradeContext;
use codex_protocol::ThreadId;
use std::time::Duration;
use std::time::Instant;

const RESTART_RESERVATION: Duration = Duration::from_secs(300);

pub struct TemporaryRestart<T> {
    ticket: T,
    until: Instant,
}

impl<T: Copy> TemporaryRestart<T> {
    pub fn reserve(ticket: T, now: Instant) -> Self {
        Self {
            ticket,
            until: now + RESTART_RESERVATION,
        }
    }

    pub fn active(&self, now: Instant) -> bool {
        now < self.until
    }

    pub fn active_ticket(&self, now: Instant) -> Option<T> {
        self.active(now).then_some(self.ticket)
    }

    pub fn until(&self) -> Instant {
        self.until
    }
}

pub fn record(
    snapshot: &mut RecoverySnapshot,
    id: ThreadId,
    interrupted: Option<InterruptedTurn>,
    upgrade: Option<UpgradeContext>,
) {
    let id = id.to_string();
    snapshot.loaded.insert(id.clone());
    if let Some(mut interrupted) = interrupted {
        interrupted.upgrade = upgrade;
        snapshot.interrupted.insert(id, interrupted);
    } else if let Some(upgrade) = upgrade {
        snapshot.reviews.insert(id, upgrade);
    }
}

#[cfg(test)]
mod tests;
