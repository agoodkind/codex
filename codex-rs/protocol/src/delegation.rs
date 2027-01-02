//! [ag] A coordination level suggests tools. The operator confirms the final permissions.
use crate::config_types::ModeKind;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use ts_rs::TS;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, TS,
)]
#[serde(rename_all = "snake_case")]
pub enum CoordinationLevel {
    #[default]
    Delegate,
    Review,
    Help,
    Share,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, TS,
)]
#[serde(deny_unknown_fields)]
pub struct Coordination {
    pub level: CoordinationLevel,
    pub inspect: bool,
    pub web: bool,
    pub commands: bool,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, TS,
)]
pub struct DelegationMode {
    pub coordination: Coordination,
    /// Identify a saved pair independently of its position in the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pair: Option<[u8; 16]>,
}

impl CoordinationLevel {
    pub const ALL: [Self; 4] = [Self::Delegate, Self::Review, Self::Help, Self::Share];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Delegate => "Delegate Everything",
            Self::Review => "Verify and Review Only",
            Self::Help => "Help with the Work",
            Self::Share => "Share the Work Equally",
        }
    }

    pub const fn instructions(self) -> &'static str {
        match self {
            Self::Delegate => {
                "Assign all substantive work to subagents. Coordinate assignments and summarize their results."
            }
            Self::Review => {
                "Delegate implementation to subagents. Independently review changes and evidence, identify problems and ask subagents for corrections."
            }
            Self::Help => {
                "Delegate most implementation to subagents. Handle smaller changes, resolve problems and integrate their work."
            }
            Self::Share => {
                "Split substantial work roughly evenly. Assign independent tasks to subagents and complete a distinct substantial part yourself."
            }
        }
    }

    pub const fn suggested(self) -> Coordination {
        Coordination {
            level: self,
            inspect: !matches!(self, Self::Delegate),
            web: false,
            commands: matches!(self, Self::Help | Self::Share),
        }
    }
}

impl DelegationMode {
    pub const DEFAULT: Self = Self {
        coordination: CoordinationLevel::Delegate.suggested(),
        pair: None,
    };
}

impl Coordination {
    pub fn label(self) -> String {
        let label = self.level.label();
        if self == self.level.suggested() {
            label.into()
        } else {
            format!("{label} (custom)")
        }
    }

    pub fn mode(self) -> ModeKind {
        ModeKind::Coordinated(DelegationMode {
            coordination: self,
            pair: None,
        })
    }
}

impl ModeKind {
    pub const fn coordination(self) -> Option<Coordination> {
        match self {
            Self::Coordinated(mode) => Some(mode.coordination),
            Self::Delegation => Some(CoordinationLevel::Delegate.suggested()),
            Self::DelegationFiles => Some(CoordinationLevel::Review.suggested()),
            Self::DelegationWeb => Some(Coordination {
                web: true,
                ..CoordinationLevel::Review.suggested()
            }),
            _ => None,
        }
    }

    pub fn pair_key(self) -> Option<[u8; 16]> {
        match self {
            Self::Coordinated(mode) => mode.pair,
            _ => None,
        }
    }

    pub fn with_pair(self, pair: Option<[u8; 16]>) -> Self {
        match self.coordination() {
            Some(coordination) => Self::Coordinated(DelegationMode { coordination, pair }),
            None => self,
        }
    }

    pub fn preset(self) -> Self {
        if self.is_delegation() {
            Self::Delegation
        } else {
            self
        }
    }
}
