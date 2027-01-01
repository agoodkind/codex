//! [ag] Keep temporary suggestions out of chat history and isolate provider choices.

use std::collections::VecDeque;

#[cfg(test)]
mod tests;

const HIDDEN_THREADS: usize = 32;

pub enum Event {
    Started { ephemeral: bool, suggestion: bool },
    ItemCompleted,
    TurnCompleted,
    Usage,
    ProviderLimits,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Forward,
    Hide,
    Visible,
}

/// A thread can start before the client registers the response channel.
pub fn route<Key: Eq>(
    hidden: &mut VecDeque<Key>,
    key: Key,
    registered: bool,
    event: Event,
) -> Route {
    if matches!(
        event,
        Event::Started {
            ephemeral: true,
            suggestion: true
        }
    ) {
        hidden.push_back(key);
        if hidden.len() > HIDDEN_THREADS {
            hidden.pop_front();
        }
        return Route::Hide;
    }
    if registered {
        return match event {
            Event::ItemCompleted | Event::TurnCompleted | Event::Usage | Event::ProviderLimits => {
                Route::Forward
            }
            Event::Started { .. } | Event::Other => Route::Hide,
        };
    }
    if hidden.contains(&key) {
        Route::Hide
    } else {
        Route::Visible
    }
}

pub struct Request {
    pub same_thread: bool,
    pub model_available: bool,
    pub manual: bool,
    pub automatic_enabled: bool,
    pub temporary_side: bool,
    pub ephemeral: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Initialization {
    Reuse,
    Load,
    Refresh,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Cache {
    pub persistent: bool,
    pub initialization: Initialization,
}

impl Request {
    pub fn cache(
        self,
        already_loaded: bool,
        take_stash_refresh: impl FnOnce() -> bool,
    ) -> Option<Cache> {
        if !self.same_thread || !self.model_available || (!self.manual && !self.automatic_enabled) {
            return None;
        }

        let persistent = !self.temporary_side && !self.ephemeral;
        let initialization = if self.manual {
            Initialization::Reuse
        } else if take_stash_refresh() {
            Initialization::Refresh
        } else if persistent && !already_loaded {
            Initialization::Load
        } else {
            Initialization::Reuse
        };
        Some(Cache {
            persistent,
            initialization,
        })
    }
}

/// A different provider cannot inherit the chat's service tier.
pub fn provider<'a, Info>(
    selected: &str,
    current: &str,
    info: &'a Info,
    tier: Option<&str>,
    lookup: impl FnOnce() -> Option<&'a Info>,
) -> (Option<&'a Info>, Option<String>) {
    if selected == current {
        (Some(info), tier.map(str::to_owned))
    } else {
        (lookup(), None)
    }
}

pub fn use_low_effort(rename: bool, external: bool, supports_low: impl FnOnce() -> bool) -> bool {
    rename || (external && supports_low())
}

pub const DISABLED_FOR_SUGGESTIONS: [&str; 3] = [
    "agents.enabled",
    "features.sleep_tool",
    "features.send_message_to_user_async",
];

pub fn isolated_config(suggestion: bool) -> std::collections::HashMap<String, serde_json::Value> {
    let mut config = std::collections::HashMap::from([
        ("features.apps".to_string(), false.into()),
        ("features.code_mode".to_string(), false.into()),
        ("features.code_mode_only".to_string(), false.into()),
        ("features.context_management".to_string(), false.into()),
        ("features.current_time_reminder".to_string(), false.into()),
        ("features.deferred_executor".to_string(), false.into()),
        ("features.enable_fanout".to_string(), false.into()),
        ("features.goals".to_string(), false.into()),
        ("features.hooks".to_string(), false.into()),
        ("features.image_generation".to_string(), false.into()),
        ("features.memories".to_string(), false.into()),
        ("features.multi_agent".to_string(), false.into()),
        ("features.multi_agent_v2".to_string(), false.into()),
        ("features.plugins".to_string(), false.into()),
        (
            "features.request_permissions_tool".to_string(),
            false.into(),
        ),
        ("features.shell_snapshot".to_string(), false.into()),
        ("features.shell_tool".to_string(), false.into()),
        ("features.standalone_web_search".to_string(), false.into()),
        ("features.token_budget".to_string(), false.into()),
        ("features.tool_suggest".to_string(), false.into()),
        ("features.unified_exec".to_string(), false.into()),
        ("features.view_image".to_string(), false.into()),
        ("cloud.skills.enabled".to_string(), false.into()),
        ("skills.include_instructions".to_string(), false.into()),
        // [ag] Background requests cannot ask the operator to change modes.
        (
            "include_collaboration_mode_instructions".to_string(),
            false.into(),
        ),
        (
            "tools.experimental_request_user_input.enabled".to_string(),
            false.into(),
        ),
        ("tools.history".to_string(), false.into()),
        ("tools.notes.enabled".to_string(), false.into()),
        ("tools.notes.recent".to_string(), "none".into()),
        ("tools.update_plan.enabled".to_string(), false.into()),
        ("web_search".to_string(), "disabled".into()),
    ]);
    if suggestion {
        // Fork history can select a multi-agent version independently of feature flags.
        for setting in DISABLED_FOR_SUGGESTIONS {
            config.insert(setting.to_owned(), false.into());
        }
    }
    config
}

pub fn disable_mcp(
    config: &mut std::collections::HashMap<String, serde_json::Value>,
    mut servers: serde_json::Map<String, serde_json::Value>,
) {
    for server in servers.values_mut() {
        *server = serde_json::json!({ "enabled": false });
    }
    config.insert(
        "mcp_servers".to_string(),
        serde_json::Value::Object(servers),
    );
}
