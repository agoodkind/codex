//! [ag] Delegation keeps the active pair independent of list order.
pub use codex_protocol::delegation::Coordination as Access;
use codex_protocol::openai_models::ReasoningEffort;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Delegation {
    pub pairs: Vec<Pair>,
    pub access: Access,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Pair {
    pub coordinator: Target,
    pub subagent: Target,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Selection {
    pub pair: Pair,
    pub previous: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReasoningEffort>,
}

impl Pair {
    /// The selection survives reordering and never silently selects a replacement pair.
    pub fn key(&self) -> [u8; 16] {
        let bytes = serde_json::to_vec(self).expect("model pairs contain only strings");
        let digest = Sha256::digest(bytes);
        let mut key = [0; 16];
        key.copy_from_slice(&digest[..16]);
        key
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StartupMode {
    #[default]
    Default,
    Plan,
    Delegation,
}
impl StartupMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Plan => "Plan",
            Self::Delegation => "Delegation",
        }
    }
}

impl Delegation {
    pub fn subagent(&self, key: [u8; 16]) -> Option<super::SubagentModel> {
        let target = &self.pairs.iter().find(|pair| pair.key() == key)?.subagent;
        Some(super::SubagentModel {
            provider: target.provider.clone(),
            model: target.model.clone(),
            mode: super::SubagentModelMode::Force,
        })
    }
}
