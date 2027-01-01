//! [ag] Resolve the acceptance key for an automatic suggestion in the current terminal.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcceptKey {
    Tab,
    Space,
    Right,
}

/// After acceptance, suppress repeats until release or a different input.
#[derive(Default)]
pub struct RepeatGuard {
    accepted: Option<AcceptKey>,
}

impl RepeatGuard {
    pub fn accept(&mut self, key: AcceptKey) {
        self.accepted = Some(key);
    }

    pub fn release(&mut self, key: Option<AcceptKey>) {
        if self.accepted == key {
            self.accepted = None;
        }
    }

    /// Some terminals send multiple Tab presses while the key stays down.
    pub fn suppress(&mut self, unmodified: Option<AcceptKey>, repeated: bool) -> bool {
        if let Some(key) = unmodified
            && self.accepted == Some(key)
            && (repeated || key == AcceptKey::Tab)
        {
            return true;
        }
        self.accepted = None;
        false
    }
}

#[derive(Clone, Debug, Default)]
pub struct SuggestionKeys {
    configured: Option<AcceptKey>,
    mobile: Arc<AtomicBool>,
}

impl SuggestionKeys {
    pub fn new(configured: Option<AcceptKey>) -> Self {
        Self {
            configured,
            ..Self::default()
        }
    }

    // Each refresh gets a new flag so an older query cannot overwrite its result.
    pub fn refresh(&mut self, block: &str) -> Option<Arc<AtomicBool>> {
        if self.configured.is_some() || !block.starts_with("block:") {
            return None;
        }
        self.mobile = Arc::new(AtomicBool::new(false));
        Some(Arc::clone(&self.mobile))
    }

    pub fn accepts(&self, key: AcceptKey) -> bool {
        match self.configured {
            Some(configured) => key == configured,
            None => {
                key == AcceptKey::Tab
                    || (key == AcceptKey::Space && self.mobile.load(Ordering::Relaxed))
            }
        }
    }
}

pub fn mobile_block_owner(session: &serde_json::Value, block: &str) -> bool {
    let owner = session["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|window| window["layers"].as_array().into_iter().flatten())
        .flat_map(|layer| layer["blocks"].as_array().into_iter().flatten())
        .find(|pane| pane["block_id"] == block)
        .and_then(|pane| pane["owner"].as_str());
    let Some(owner) = owner.filter(|id| !id.is_empty()) else {
        return false;
    };
    session["clients"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|client| {
            client["client_id"] == owner
                && client["connection_state"] == "connected"
                && client["info"]["kind"] == "app"
                && matches!(client["info"]["platform"].as_str(), Some("ios" | "android"))
        })
}

pub struct Visibility {
    pub focused: bool,
    pub terminal_focused: bool,
    pub input_enabled: bool,
    pub bash_mode: bool,
    pub blocked: bool,
    pub empty: bool,
    pub popup_active: bool,
    pub paste_active: bool,
}

impl Visibility {
    pub fn visible(&self) -> bool {
        self.focused
            && self.terminal_focused
            && self.input_enabled
            && !self.bash_mode
            && !self.blocked
            && self.empty
            && !self.popup_active
            && !self.paste_active
    }
}

pub fn hide_automatic(running: bool, starting_mcp_only: bool, queueing: bool) -> bool {
    (running && !starting_mcp_only) || queueing
}
