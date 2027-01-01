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

#[derive(Debug, Default)]
pub struct LocalRequests {
    active: usize,
    starts: usize,
}

impl LocalRequests {
    pub fn starts(&self) -> usize {
        self.starts
    }

    pub fn track(&mut self, kind: Option<ChatRequest>) {
        self.active += 1;
        self.starts += usize::from(kind == Some(ChatRequest::Start));
    }

    pub fn release(&mut self, kind: ChatRequest, rolling: bool) -> bool {
        self.active -= 1;
        self.starts -= usize::from(kind == ChatRequest::Start);
        !self.is_active() && !rolling
    }

    pub fn is_active(&self) -> bool {
        self.active != 0
    }
}

pub fn should_check_idle(active: usize, running: usize) -> bool {
    active == 0 && running == 0
}

pub fn can_reserve_idle(
    closed: bool,
    pause: Option<&Pause>,
    admission_unchanged: impl FnOnce() -> bool,
    running: impl FnOnce() -> usize,
) -> bool {
    !closed && pause.is_none() && admission_unchanged() && running() == 0
}

pub fn can_confirm_restart(active: usize) -> bool {
    active == 0
}
