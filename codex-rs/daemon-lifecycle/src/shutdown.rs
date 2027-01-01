use std::time::Duration;

#[derive(Debug, Eq, PartialEq)]
pub enum ShutdownPoll {
    Wait,
    Force,
    Deadline,
}

impl ShutdownPoll {
    pub fn check(
        after_deadline: bool,
        forced: bool,
        elapsed: impl FnOnce() -> Duration,
        grace: Duration,
    ) -> Self {
        if after_deadline {
            Self::Deadline
        } else if !forced && elapsed() >= grace {
            Self::Force
        } else {
            Self::Wait
        }
    }
}
