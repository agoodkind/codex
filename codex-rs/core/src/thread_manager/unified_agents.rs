//! [ag] Select a worker runtime for the fork without changing upstream history readers.
use super::*;
use codex_child_policy::runtime;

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
        runtime::for_turn(config.agents_enabled, model, selected)
    }

    pub(crate) fn select(
        &self,
        config: &Config,
        history: &InitialHistory,
        source: Option<&SessionSource>,
        inherited: Option<MultiAgentVersion>,
        model: Option<MultiAgentVersion>,
    ) -> MultiAgentVersion {
        runtime::select(
            config.agents_enabled,
            matches!(history, InitialHistory::Resumed(_)),
            source,
            inherited,
            model,
        )
    }
}
