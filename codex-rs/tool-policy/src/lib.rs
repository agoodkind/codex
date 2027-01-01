//! [ag] Select coordinator tools and interactive controls before core registers handlers.

use codex_protocol::protocol::SessionSource;
use codex_protocol::request_user_input::RequestUserInputQuestion;

pub mod delegation;
pub mod inspection;
pub mod spawn;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAccess {
    Hidden,
    Preview,
    Interactive,
}

impl PlanAccess {
    pub fn select(
        source: &SessionSource,
        restricted: bool,
        supports_elicitation: bool,
        mode_instructions: bool,
    ) -> Self {
        if restricted || !supports_elicitation || !mode_instructions {
            return Self::Hidden;
        }
        match source {
            SessionSource::Cli | SessionSource::VSCode => Self::Interactive,
            SessionSource::Custom(name) if name == "thread_sample" => Self::Preview,
            _ => Self::Hidden,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Picker {
    DirectModelOnly,
    Discoverable,
}

#[derive(Clone, Copy)]
pub struct Questions {
    pub enabled: bool,
    pub blocking_only: bool,
    pub restricted: bool,
}

impl Questions {
    pub fn picker(self) -> Option<Picker> {
        if !self.enabled || (self.blocking_only && self.restricted) {
            return None;
        }
        Some(if self.blocking_only {
            Picker::DirectModelOnly
        } else {
            Picker::Discoverable
        })
    }

    pub fn coordinator_picker(self) -> bool {
        self.enabled && !self.restricted
    }

    pub fn async_picker(self) -> bool {
        !self.blocking_only && self.enabled && !self.restricted
    }

    pub fn async_messages(self, root: bool, subagent: bool) -> bool {
        !self.blocking_only && (root || subagent)
    }
}

pub fn can_ask_in_background(questions: &[RequestUserInputQuestion]) -> bool {
    !questions.iter().any(|question| question.is_secret)
}

pub fn violates_sandbox_requirement<'a, Environments>(
    required: bool,
    turn: impl FnOnce() -> codex_protocol::models::PermissionProfile,
    environments: impl FnOnce() -> Environments,
) -> bool
where
    Environments: Iterator<Item = &'a codex_protocol::models::PermissionProfile>,
{
    use codex_protocol::models::PermissionProfile;

    required
        && (!matches!(turn(), PermissionProfile::Managed { .. })
            || environments().any(|profile| !matches!(profile, PermissionProfile::Managed { .. })))
}

pub fn allows_nested_tool(
    namespace_excluded: bool,
    strict_third_party: impl FnOnce() -> bool,
    third_party_tool: impl FnOnce() -> bool,
) -> bool {
    !namespace_excluded || (strict_third_party() && third_party_tool())
}
