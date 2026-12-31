//! [ag] Decide which queue shortcuts to show and when a refreshed menu keeps its search.

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct QueueActions {
    pub take_back: bool,
    pub send_now: bool,
    pub edit_last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendKey {
    Enter,
    Configured,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shortcuts {
    pub edit_last: bool,
    pub take_back: bool,
    pub send_now: Option<SendKey>,
}

impl QueueActions {
    /// Plain Enter and Escape belong to the draft while the user edits it.
    pub fn shortcuts(&self, empty_composer: bool, restricted: bool) -> Shortcuts {
        if restricted {
            return Shortcuts::default();
        }
        let send_key = if empty_composer {
            SendKey::Enter
        } else {
            SendKey::Configured
        };
        Shortcuts {
            edit_last: empty_composer && self.edit_last,
            take_back: self.take_back,
            send_now: self.send_now.then_some(send_key),
        }
    }
}

/// An empty inherited query would activate search during an MCP server refresh.
pub fn refresh_search<'a>(
    view_id: &str,
    searchable: bool,
    initial: &mut Option<String>,
    previous: impl FnOnce() -> Option<&'a str>,
) {
    if !searchable || initial.is_some() {
        return;
    }
    let mcp = matches!(view_id, "mcp-servers" | "mcp-server");
    *initial = previous()
        .filter(|query| !mcp || !query.is_empty())
        .map(str::to_owned);
}
