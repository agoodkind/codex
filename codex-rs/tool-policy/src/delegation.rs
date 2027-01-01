//! [ag] Restrict the coordinator to the operator's selected delegation mode.

use codex_protocol::ToolName;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SessionSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coordinator(ModeKind);

#[derive(Debug, PartialEq, Eq)]
pub enum Extension {
    Search,
    Channel,
    Hidden,
}

impl Coordinator {
    pub fn select(source: &SessionSource, mode: Option<ModeKind>) -> Option<Self> {
        if source.is_non_root_agent() {
            return None;
        }
        mode.filter(|mode| mode.is_delegation()).map(Self)
    }

    pub fn mode(self) -> ModeKind {
        self.0
    }

    pub fn inspection(self, has_environment: bool) -> bool {
        has_environment && self.0.coordination().is_some_and(|access| access.inspect)
    }

    pub fn web(self) -> bool {
        self.0.coordination().is_some_and(|access| access.web)
    }

    pub fn commands(self) -> bool {
        self.0.coordination().is_some_and(|access| access.commands)
    }

    pub fn extension(
        self,
        name: &ToolName,
        version: MultiAgentVersion,
        agent_namespace: Option<&str>,
        search_enabled: impl FnOnce() -> bool,
    ) -> Extension {
        if self.web()
            && name.namespace.as_deref() == Some("web")
            && name.name == "run"
            && search_enabled()
        {
            return Extension::Search;
        }
        if version == MultiAgentVersion::V3
            && name.namespace.as_deref() == agent_namespace
            && matches!(name.name.as_str(), "post" | "subscribe" | "unsubscribe")
        {
            return Extension::Channel;
        }
        Extension::Hidden
    }
}

/// A literal file search may match spaces. A web query must include non-whitespace text.
pub fn valid_web_query(text: &str) -> bool {
    !text.trim().is_empty()
}

pub fn model_allows_delegation(
    has_agent_path: bool,
    model_version: Option<MultiAgentVersion>,
) -> bool {
    !has_agent_path || model_version.is_some_and(MultiAgentVersion::uses_v2_runtime)
}

pub fn native_agent_tools(
    runtime: MultiAgentVersion,
    has_agent_path: bool,
    model_version: Option<MultiAgentVersion>,
    disabled: bool,
    legacy_depth_allowed: impl FnOnce() -> bool,
) -> bool {
    match runtime {
        MultiAgentVersion::Disabled => false,
        MultiAgentVersion::V1 => legacy_depth_allowed(),
        MultiAgentVersion::V2 => {
            !disabled && model_allows_delegation(has_agent_path, model_version)
        }
        MultiAgentVersion::V3 => {
            // Even workers without delegation support need to report results and stop themselves.
            !disabled && (!has_agent_path || model_version != Some(MultiAgentVersion::Disabled))
        }
    }
}
