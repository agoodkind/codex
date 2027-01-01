use super::*;

#[derive(Clone)]
pub(super) enum BoardToken {
    Fixed(AccessToken),
    Environment(String),
}

impl BoardToken {
    pub(super) fn resolve(&self) -> Result<AccessToken> {
        match self {
            Self::Fixed(token) => Ok(token.clone()),
            Self::Environment(name) => {
                let value = codex_protocol::launch_environment::var(name).map_err(|_| {
                    CodexErr::InvalidRequest(
                        "message-board credential environment variable is missing or invalid"
                            .into(),
                    )
                })?;
                AccessToken::new(value).map_err(|err| CodexErr::InvalidRequest(err.to_string()))
            }
        }
    }
}
