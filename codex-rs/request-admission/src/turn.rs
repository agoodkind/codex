//! [ag] Decide whether a local request can reuse a start permit during a rolling update.

#[cfg(test)]
mod tests;

// [ag] During an update, clients can still attach and answer a running turn.
#[derive(Debug, PartialEq)]
pub enum Pause {
    Workspace,
    Rolling,
    Updating,
    Restarting,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ChatRequest {
    Start,
    Continue,
    CoreStart,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Admit,
    Track,
    Reject,
}

pub fn during_update(
    pause: Option<&Pause>,
    allow: bool,
    local: Option<ChatRequest>,
    starts: Option<usize>,
) -> Decision {
    match (pause, local) {
        (Some(Pause::Rolling), Some(kind)) => match starts {
            None => Decision::Reject,
            Some(0) if kind == ChatRequest::CoreStart => Decision::Reject,
            Some(_) => Decision::Track,
        },
        (Some(Pause::Updating | Pause::Rolling), _) if !allow => Decision::Reject,
        _ => Decision::Admit,
    }
}
