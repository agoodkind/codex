//! [ag] Delegation keeps team preferences independent of list order.
pub use codex_protocol::delegation::Coordination as Access;
use codex_protocol::openai_models::ReasoningEffort;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Delegation {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<Pair>,
    pub teams: Vec<Team>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_team: Option<String>,
    pub provider_overrides: BTreeMap<String, String>,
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
pub struct TeamTarget {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Speed,
    Balanced,
    Deep,
}

impl Capability {
    pub const ALL: [Self; 3] = [Self::Speed, Self::Balanced, Self::Deep];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Speed => "Speed",
            Self::Balanced => "Balanced",
            Self::Deep => "Deep",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Speed => "Quick lookups, simple edits and routine tasks.",
            Self::Balanced => "Implementation, debugging and code review.",
            Self::Deep => "Complex reasoning, architecture and difficult investigations.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub id: String,
    pub capability: Capability,
    pub target: TeamTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub coordinator: TeamTarget,
    pub subagents: Vec<Member>,
}

impl Team {
    pub fn key(&self) -> [u8; 16] {
        // Legacy chats store the original 16 bytes in their collaboration mode.
        if self.id.len() == 32
            && let Ok(value) = u128::from_str_radix(&self.id, 16)
        {
            return value.to_be_bytes();
        }
        let digest = Sha256::digest(self.id.as_bytes());
        let mut key = [0; 16];
        key.copy_from_slice(&digest[..16]);
        key
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Selection {
    #[serde(alias = "pair", deserialize_with = "deserialize_team")]
    pub team: Team,
    pub previous: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReasoningEffort>,
}

fn deserialize_team<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Team, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Current(Team),
        Legacy(Pair),
    }
    Ok(match Saved::deserialize(input)? {
        Saved::Current(team) => team,
        Saved::Legacy(pair) => pair.as_team(),
    })
}

impl Pair {
    fn as_team(&self) -> Team {
        let target = |value: &Target| TeamTarget {
            provider: value.provider.clone(),
            model: value.model.clone(),
            reasoning_effort: None,
        };
        Team {
            id: format!("{:032x}", u128::from_be_bytes(self.key())),
            name: format!("{} / {}", self.coordinator.model, self.subagent.model),
            coordinator: target(&self.coordinator),
            subagents: vec![Member {
                id: "worker".into(),
                capability: Capability::Balanced,
                target: target(&self.subagent),
            }],
        }
    }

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
    pub fn normalized(&self) -> Self {
        let mut config = self.clone();
        for pair in std::mem::take(&mut config.pairs) {
            let mut team = pair.as_team();
            let base = team.name.clone();
            let id = team.id.clone();
            let mut suffix = 1;
            while config.teams.iter().any(|existing| {
                existing.name.eq_ignore_ascii_case(&team.name) || existing.key() == team.key()
            }) {
                suffix += 1;
                team.name = format!("{base} ({suffix})");
                if config.teams.iter().any(|other| other.key() == team.key()) {
                    team.id = format!("{id}-{suffix}");
                }
            }
            config.teams.push(team);
        }
        if config.default_team.is_none() {
            config.default_team = config.teams.first().map(|team| team.id.clone());
        }
        config
    }

    pub fn preferred_team(&self, provider: &str) -> Result<Option<Team>, String> {
        let config = self.normalized();
        let Some(id) = config
            .provider_overrides
            .get(provider)
            .or(config.default_team.as_ref())
        else {
            return Ok(None);
        };
        config
            .teams
            .iter()
            .find(|team| &team.id == id)
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("Team {id} is unavailable. Choose a team in Delegation."))
    }

    pub fn team_by_key(&self, key: [u8; 16]) -> Option<Team> {
        self.normalized()
            .teams
            .into_iter()
            .find(|team| team.key() == key)
    }

    pub fn validate_teams(&self) -> Result<(), String> {
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        let valid_target =
            |t: &TeamTarget| !t.provider.trim().is_empty() && !t.model.trim().is_empty();
        for team in &self.teams {
            if team.id.trim().is_empty() || !keys.insert(team.key()) {
                return Err("Each team needs a unique identifier.".into());
            }
            if team.name.trim().is_empty() || !names.insert(team.name.trim().to_lowercase()) {
                return Err("Choose a unique team name.".into());
            }
            if !valid_target(&team.coordinator) || team.subagents.is_empty() {
                return Err(format!(
                    "{} needs a coordinator and at least one subagent.",
                    team.name
                ));
            }
            let mut members = HashSet::new();
            for member in &team.subagents {
                if member.id.trim().is_empty()
                    || !members.insert(&member.id)
                    || !valid_target(&member.target)
                {
                    return Err(format!(
                        "Check the subagent identifiers and models in {}.",
                        team.name
                    ));
                }
            }
        }
        for id in self
            .default_team
            .iter()
            .chain(self.provider_overrides.values())
        {
            if !self.teams.iter().any(|team| &team.id == id) {
                return Err(format!("Team {id} is unavailable. Choose a saved team."));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
