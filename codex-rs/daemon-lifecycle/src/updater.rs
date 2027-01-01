use std::time::Duration;

pub const SOCKET_TIMEOUT: Duration = Duration::from_secs(30);
pub const SOCKET_POLL: Duration = Duration::from_millis(50);

pub fn check_replacement_owner(remaining: Duration) -> bool {
    remaining <= SOCKET_TIMEOUT - Duration::from_secs(1)
}

#[derive(Debug, Eq, PartialEq)]
pub enum UnreadyUpdater {
    WaitForPublication,
    Stop,
}

impl UnreadyUpdater {
    pub fn decide(has_latest_marker: bool) -> Self {
        if has_latest_marker {
            Self::WaitForPublication
        } else {
            Self::Stop
        }
    }
}
