use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum VersionReportError {
    MissingSeparator,
    MissingVersion,
}

impl fmt::Display for VersionReportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::MissingSeparator => "app-server user-agent omitted version separator",
            Self::MissingVersion => "app-server user-agent omitted version",
        })
    }
}

impl std::error::Error for VersionReportError {}

pub fn version_from_user_agent(user_agent: &str) -> Result<&str, VersionReportError> {
    let (_originator, rest) = user_agent
        .split_once('/')
        .ok_or(VersionReportError::MissingSeparator)?;
    let version = rest
        .split_whitespace()
        .next()
        .filter(|version| !version.is_empty())
        .ok_or(VersionReportError::MissingVersion)?;
    Ok(version)
}

#[derive(Debug, Eq, PartialEq)]
pub enum FailedProbe {
    Retry,
    ChildExited,
    Deadline,
}

impl FailedProbe {
    pub fn classify(deadline_reached: bool, child_exited: bool) -> Self {
        if deadline_reached {
            Self::Deadline
        } else if child_exited {
            Self::ChildExited
        } else {
            Self::Retry
        }
    }
}

#[cfg(test)]
mod tests;
