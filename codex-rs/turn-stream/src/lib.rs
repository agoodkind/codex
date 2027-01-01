//! [ag] Decide which reasoning summaries to display and when a response can pause a turn.

use std::collections::HashMap;

pub mod lifecycle;
pub mod reaction;
pub mod step;

#[cfg(test)]
mod tests;

enum Part {
    Heading,
    Text,
}

enum Delivery {
    Deltas,
    Sequential,
    FillMissing(HashMap<i64, Part>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Summary {
    Text,
    SectionThenText,
}

pub struct Summaries(Delivery);

impl Summaries {
    pub fn new(is_openai: bool, sequential_cutoff: bool) -> Self {
        if !is_openai {
            return Self(Delivery::FillMissing(HashMap::new()));
        }
        if sequential_cutoff {
            return Self(Delivery::Sequential);
        }
        Self(Delivery::Deltas)
    }

    pub fn start_item(&mut self) {
        if let Delivery::FillMissing(parts) = &mut self.0 {
            parts.clear();
        }
    }

    pub fn observe_heading(&mut self, index: i64) {
        if let Delivery::FillMissing(parts) = &mut self.0 {
            parts.entry(index).or_insert(Part::Heading);
        }
    }

    pub fn observe_delta(&mut self, index: i64, delta: &str) {
        if let Delivery::FillMissing(parts) = &mut self.0
            && !delta.is_empty()
        {
            parts.insert(index, Part::Text);
        }
    }

    /// Some providers send the entire summary only when the part ends.
    pub fn finish(&mut self, index: i64, text: &str, initial: &[String]) -> Option<Summary> {
        match &mut self.0 {
            Delivery::Deltas => return None,
            Delivery::Sequential => {}
            Delivery::FillMissing(parts) => {
                let position = usize::try_from(index).ok()?;
                if text.is_empty() || initial.get(position).is_some_and(|part| !part.is_empty()) {
                    return None;
                }
                match parts.insert(index, Part::Text) {
                    Some(Part::Text) => return None,
                    Some(Part::Heading) => return Some(Summary::Text),
                    None => {}
                }
            }
        }
        if index > 0 {
            Some(Summary::SectionThenText)
        } else {
            Some(Summary::Text)
        }
    }
}

#[derive(Default)]
pub struct PendingQuestion {
    call_id: Option<String>,
}

impl PendingQuestion {
    pub fn observe_call(&mut self, name: &str, call_id: &str) {
        if matches!(
            name,
            "request_user_input" | "request_permissions" | "exec_command"
        ) {
            self.call_id = Some(call_id.to_owned());
        }
    }

    /// Only a single waiting question can replace the tool drain.
    pub fn waiting_call(
        self,
        finished: bool,
        in_flight: usize,
        completed: usize,
    ) -> Option<String> {
        self.call_id
            .filter(|_| finished && in_flight == 1 && completed == 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Interrupted,
    Complete,
}

impl Completion {
    pub fn after_response(draining_for_mailbox: bool, tools_cancelled: bool) -> Self {
        if draining_for_mailbox || tools_cancelled {
            Self::Interrupted
        } else {
            Self::Complete
        }
    }

    pub fn can_pause_for_update(
        self,
        model_needs_follow_up: bool,
        mailbox_preempted: bool,
        unfinished_plan: bool,
    ) -> bool {
        self == Self::Complete && model_needs_follow_up && !mailbox_preempted && !unfinished_plan
    }

    pub fn can_publish_reaction(self, response_completed: bool, mailbox_preempted: bool) -> bool {
        self == Self::Complete && response_completed && !mailbox_preempted
    }
}

/// A replaced response can resume only while its enclosing turn still runs.
pub fn resume_after_replacement(response_replaced: bool, turn_cancelled: bool) -> bool {
    response_replaced && !turn_cancelled
}

/// Keep the accounting channel open while streaming or until settlement begins.
pub fn await_accounting_only(streaming: bool, settlement_started: impl FnOnce() -> bool) -> bool {
    streaming || !settlement_started()
}
