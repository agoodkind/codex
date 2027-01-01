//! [ag] Select a worker runtime from the session origin and inherited version.

use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SessionSource;
use codex_protocol::protocol::SubAgentSource;

#[cfg(test)]
mod tests;

/// The model can disable the selected runtime but cannot switch its version.
pub fn for_turn(
    agents_enabled: bool,
    model: Option<MultiAgentVersion>,
    selected: MultiAgentVersion,
) -> MultiAgentVersion {
    if !agents_enabled || model == Some(MultiAgentVersion::Disabled) {
        MultiAgentVersion::Disabled
    } else {
        selected
    }
}

pub fn select(
    agents_enabled: bool,
    resumed: bool,
    source: Option<&SessionSource>,
    inherited: Option<MultiAgentVersion>,
    model: Option<MultiAgentVersion>,
) -> MultiAgentVersion {
    use MultiAgentVersion::*;
    let selected = match (inherited, source) {
        (Some(Disabled), _) => Disabled,
        // Only legacy recovery can reopen a child without a task path.
        (
            Some(V1),
            Some(SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
                agent_path: None, ..
            })),
        ) => V1,
        (Some(V3), Some(SessionSource::SubAgent(SubAgentSource::ThreadSpawn { .. }))) => V3,
        (Some(V3), _) if resumed => V3,
        _ => V2,
    };
    for_turn(agents_enabled, model, selected)
}

pub enum Interruption {
    Thread,
    Worker,
}

impl Interruption {
    pub fn select(version: MultiAgentVersion) -> Self {
        match version {
            MultiAgentVersion::Disabled | MultiAgentVersion::V1 => Self::Thread,
            MultiAgentVersion::V2 | MultiAgentVersion::V3 => Self::Worker,
        }
    }
}
