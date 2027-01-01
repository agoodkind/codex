//! [ag] The foreground terminal asks for Keychain access only after an explicit choice.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessChoice {
    Proceed,
    Later,
    Never,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Skip,
    ProbeSilently,
    Include,
}

pub fn request(manual: bool, suppressed: bool, attempted: bool) -> Request {
    if manual {
        Request::Include
    } else if suppressed || attempted {
        Request::Skip
    } else {
        Request::ProbeSilently
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    CheckAccess,
    Remind { reset_attempts: bool },
    Suppress,
}

impl AccessChoice {
    pub fn from_prompt(line: &str) -> Self {
        match line.trim() {
            "1" => Self::Proceed,
            "3" => Self::Never,
            _ => Self::Later,
        }
    }

    pub fn decide(self, manual: bool) -> Decision {
        match self {
            Self::Proceed => Decision::CheckAccess,
            Self::Never => Decision::Suppress,
            Self::Later => Decision::Remind {
                reset_attempts: manual,
            },
        }
    }
}

/// A one-time grant may still leave the background daemon unable to read an item.
pub fn remember_attempt(still_blocked: bool, still_pending: bool) -> bool {
    still_blocked && still_pending
}
