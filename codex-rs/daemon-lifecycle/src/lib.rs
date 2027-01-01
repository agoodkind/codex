//! [ag] Decide which server owns the public socket and how an update ends.

pub mod readiness; // [ag]
pub mod shutdown;
pub mod updater; // [ag] // [ag]

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Unmanaged,
    Public,
    Standby,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Command {
    Ignore,
    Promote,
    Control,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Update {
    Ignore,
    Drain,
    ReturnChats,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Completion {
    Shutdown,
    Resume,
    KeepStopping,
}

impl Role {
    pub fn at_startup(managed: bool, successor: bool, private_socket: bool) -> Self {
        if !managed {
            return Self::Unmanaged;
        }
        if successor && private_socket {
            return Self::Standby;
        }
        Self::Public
    }

    pub fn owns_public_socket(self) -> bool {
        self == Self::Public
    }

    pub fn starts_remote_control(self) -> bool {
        self != Self::Standby
    }

    pub fn manages_updates(self) -> bool {
        self != Self::Unmanaged
    }

    pub fn command(self, command: &str) -> Command {
        if !self.manages_updates() {
            return Command::Ignore;
        }
        if command.starts_with("promote:") {
            return if self == Self::Standby {
                Command::Promote
            } else {
                Command::Ignore
            };
        }
        Command::Control
    }

    pub fn accepts_prepare(self, pending: bool, stopping: bool) -> bool {
        self != Self::Standby && !pending && !stopping
    }

    pub fn update(self, pending: bool, stopping: bool) -> Update {
        if pending || stopping {
            return Update::Ignore;
        }
        if self == Self::Standby {
            return Update::ReturnChats;
        }
        Update::Drain
    }
}

impl Completion {
    /// A canceled update cannot resume queued work during a separate shutdown.
    pub fn decide(confirmed: bool, stopping: bool) -> Self {
        if confirmed {
            return Self::Shutdown;
        }
        if stopping {
            return Self::KeepStopping;
        }
        Self::Resume
    }
}

pub fn same_process_observation<T: Eq>(before: &(bool, T), after: &(bool, T)) -> bool {
    before == after
}
