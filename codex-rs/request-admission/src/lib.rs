//! [ag] Choose which requests can proceed during a daemon update.

#[derive(Clone, Copy)]
pub enum Request<'a> {
    NewChat,
    Resume(&'a str),
    Detach(&'a str),
    Queue(&'a str),
    ChangeSettings,
    StartTurn(&'a str),
    Steer(&'a str),
    Write,
    TurnWork,
    Other,
}

pub mod turn;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub enum Gate<'a> {
    Global,
    DuringUpdate,
    Resume(&'a str),
    Continue(&'a str),
    Start(&'a str),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Admission<'a> {
    pub gate: Gate<'a>,
    pub recheck: bool,
}

impl<'a> Request<'a> {
    /// Select the gate and whether the request rechecks it after serialization.
    pub fn classify(self, rolling: impl Fn() -> bool) -> Option<Admission<'a>> {
        let gate = match self {
            Self::NewChat => Gate::DuringUpdate,
            Self::Resume(id) => Gate::Resume(id),
            Self::Detach(id) | Self::Queue(id) if rolling() => Gate::Continue(id),
            Self::ChangeSettings | Self::Write => Gate::Global,
            Self::Queue(_) | Self::Steer(_) | Self::StartTurn(_) | Self::TurnWork => {
                return Some(Admission {
                    gate: self.execution_gate(),
                    recheck: true,
                });
            }
            Self::Detach(_) | Self::Other => return None,
        };
        Some(Admission {
            gate,
            recheck: false,
        })
    }

    /// Serialized turn work must check its original writer even after the update phase changes.
    pub fn execution_gate(self) -> Gate<'a> {
        match self {
            Self::StartTurn(thread) => Gate::Start(thread),
            Self::Steer(thread) => Gate::Continue(thread),
            _ => Gate::Global,
        }
    }
}
