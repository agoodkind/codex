//! [ag] Choose when a prepared step can replace the current settings.

#[cfg(test)]
mod tests;

pub struct StepInput {
    pub guardian_selected: bool,
    pub input_has_additional_context: bool,
    pub continuation: bool,
    pub can_drain_input: bool,
    pub drained_input: bool,
    pub instant_interrupt: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepSelection {
    Immediate,
    AfterInputHooks,
    AfterSteerCheck,
}

impl StepSelection {
    pub fn select(input: StepInput) -> Self {
        if input.guardian_selected {
            return Self::Immediate;
        }
        if input.input_has_additional_context {
            // UserPromptSubmit can reject the input and keep the current settings.
            return Self::AfterInputHooks;
        }
        if input.continuation
            && input.can_drain_input
            && !input.drained_input
            && input.instant_interrupt
        {
            // An opener must sample its initial prompt even when a late steer arrives.
            return Self::AfterSteerCheck;
        }
        Self::Immediate
    }

    pub fn is_speculative(self) -> bool {
        matches!(self, Self::AfterInputHooks | Self::AfterSteerCheck)
    }

    pub fn retry_before_sampling(self, steer_arrived: bool) -> bool {
        self == Self::AfterSteerCheck && steer_arrived
    }
}
