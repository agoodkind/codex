//! [ag] Choose the native and shared spawn tools without widening the model catalog.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
    Prefer,
    Default,
    Force,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Providers {
    pub cross_provider: bool,
    pub shared_by_default: bool,
    pub prefer_other: bool,
    forced: bool,
}

impl Providers {
    pub fn select(
        current: &str,
        uses_env_key: bool,
        alternatives: bool,
        choice: Option<(&str, Preference)>,
    ) -> Self {
        let other = choice.is_some_and(|(provider, _)| provider != current);
        let preference = choice.map(|(_, preference)| preference);
        let prefer_other = other && preference == Some(Preference::Prefer);
        Self {
            cross_provider: alternatives,
            shared_by_default: (other && !prefer_other) || (uses_env_key && choice.is_some()),
            prefer_other,
            forced: preference == Some(Preference::Force),
        }
    }

    pub fn lookup(self, catalog_enabled: bool) -> bool {
        !self.forced && (catalog_enabled || self.cross_provider)
    }

    pub fn shared_spawn(self, spawn_allowed: bool, overrides: bool) -> bool {
        let selectable = self.cross_provider && overrides && !self.forced;
        spawn_allowed && (self.shared_by_default || selectable)
    }
}

/// The catalog can narrow the model selection but cannot add a provider or model.
pub fn constrain_catalog<T>(catalog: &mut BTreeMap<String, T>, runtime: &mut BTreeMap<String, T>) {
    catalog.remove("team_member");
    if let Some(member) = runtime.remove("team_member") {
        catalog.remove("reasoning_effort");
        catalog.insert("team_member".to_owned(), member);
    }
    catalog.remove("model_provider");
    if !runtime.contains_key("model") {
        catalog.remove("model");
    } else if catalog.contains_key("model")
        && let Some(provider) = runtime.remove("model_provider")
    {
        catalog.insert("model_provider".to_owned(), provider);
    }
}

pub fn allow_required(name: &str, has_model: bool) -> bool {
    name != "model_provider" && name != "team_member" && (name != "model" || has_model)
}
