//! [ag] Decide how MCP login storage and consent work without reading credentials.

pub mod consent;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    File,
    Keyring,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Platform {
    Mac,
    Other,
}

pub const CURRENT: Platform = if cfg!(target_os = "macos") {
    Platform::Mac
} else {
    Platform::Other
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Found,
    Missing,
    Locked,
    InteractionRequired,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sharing {
    KeepLocal,
    TryShared,
    Stop,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    ReturnResult,
    ReportKeyringError,
    DeferConsent,
    TryFile,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Logout {
    File,
    LocalKeyring,
    Both,
}

impl Platform {
    /// Only a missing local login can select the shared Keychain item.
    pub fn after_local(self, probe: Probe, sharing_allowed: bool) -> Sharing {
        if self != Self::Mac || probe == Probe::Found {
            return Sharing::KeepLocal;
        }
        if !sharing_allowed {
            return Sharing::Stop;
        }
        if probe == Probe::Missing {
            return Sharing::TryShared;
        }
        Sharing::KeepLocal
    }

    pub fn shared_store(self, mode: Mode, file: bool, openai: bool) -> bool {
        self == Self::Mac && (openai || (file && mode == Mode::Auto))
    }

    /// An explicit file selection skips the keyring. An existing client keeps its original store.
    pub fn after_keyring(self, mode: Mode, probe: Probe) -> Read {
        match probe {
            Probe::Found | Probe::Locked => Read::ReturnResult,
            Probe::InteractionRequired if self == Self::Mac => Read::DeferConsent,
            _ if mode == Mode::Auto => Read::TryFile,
            _ => Read::ReportKeyringError,
        }
    }

    pub fn allow_auto_file_write(self, lock_failed: bool) -> bool {
        self != Self::Mac && !lock_failed
    }

    pub fn logout(self, mode: Mode) -> Logout {
        match (self, mode) {
            (Self::Mac, Mode::File) => Logout::File,
            (Self::Mac, _) => Logout::LocalKeyring,
            (Self::Other, _) => Logout::Both,
        }
    }
}
