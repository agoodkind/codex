//! [ag] Select a worker runtime for the fork without changing upstream history readers.
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct UnifiedAgents;

impl ThreadManager {
    /// Use V2 for ordinary conversations and retain existing V3 workers on resume.
    pub fn with_unified_subagents(mut self) -> Self {
        let Some(state) = Arc::get_mut(&mut self.state) else {
            unreachable!("configure subagents before sharing the thread manager");
        };
        state.unified_agents = Some(UnifiedAgents);
        self
    }
}

impl UnifiedAgents {
    pub(crate) fn for_turn(
        &self,
        config: &Config,
        model: Option<MultiAgentVersion>,
        selected: MultiAgentVersion,
    ) -> MultiAgentVersion {
        if !config.agents_enabled || model == Some(MultiAgentVersion::Disabled) {
            MultiAgentVersion::Disabled
        } else {
            selected
        }
    }

    pub(crate) fn select(
        &self,
        config: &Config,
        history: &InitialHistory,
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
            (Some(V3), _) if matches!(history, InitialHistory::Resumed(_)) => V3,
            _ => V2,
        };
        self.for_turn(config, model, selected)
    }
}
