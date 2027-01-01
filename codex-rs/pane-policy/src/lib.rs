//! [ag] Decide which queue shortcuts to show and when a refreshed menu keeps its search.

pub mod input;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct QueueActions {
    pub take_back: bool,
    pub send_now: bool,
    pub steer: bool,
    pub edit_last: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shortcuts {
    pub edit_last: bool,
    pub take_back: bool,
    pub send_now: bool,
    pub steer: bool,
}

impl QueueActions {
    /// Plain Enter and Escape belong to the draft while the user edits it.
    pub fn shortcuts(&self, empty_composer: bool, restricted: bool) -> Shortcuts {
        if restricted {
            return Shortcuts::default();
        }
        Shortcuts {
            edit_last: empty_composer && self.edit_last,
            take_back: self.take_back,
            send_now: self.send_now,
            steer: empty_composer && self.send_now && self.steer,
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

/// A background event with an owner must use that backend, even while another chat has focus.
pub fn event_session<Owner, Slot>(
    owner: Option<Owner>,
    displayed: Slot,
    session_for: impl FnOnce(Owner) -> Option<Slot>,
) -> Option<Slot> {
    match owner {
        Some(owner) => session_for(owner),
        None => Some(displayed),
    }
}

pub enum Composer<Question, Notice> {
    Question(Question),
    Notice(Notice),
    Draft,
}

pub fn composer<Question, Notice>(
    question: Option<Question>,
    notice: Option<Notice>,
) -> Composer<Question, Notice> {
    if let Some(question) = question {
        Composer::Question(question)
    } else if let Some(notice) = notice {
        Composer::Notice(notice)
    } else {
        Composer::Draft
    }
}

pub fn show_voice_shortcut(voice_available: bool, side_conversation: bool) -> bool {
    voice_available && !side_conversation
}

pub fn show_stream_interrupt(
    running: bool,
    disconnected: bool,
    status_visible: bool,
    steers_pending: bool,
    streaming: bool,
) -> bool {
    running && !disconnected && !status_visible && !steers_pending && streaming
}

pub enum ParkedNotification {
    Invalidate,
    Release,
    Retain,
}

pub fn parked_notification(
    subscribed: bool,
    ended: bool,
    started_unexpectedly: bool,
    truncated: bool,
    retains_turn: impl FnOnce() -> bool,
) -> ParkedNotification {
    if started_unexpectedly && subscribed {
        ParkedNotification::Invalidate
    } else if ended || started_unexpectedly || (!subscribed && (truncated || !retains_turn())) {
        ParkedNotification::Release
    } else {
        ParkedNotification::Retain
    }
}

pub fn keep_view(
    selected: bool,
    keep_subscribed: bool,
    connecting: impl FnOnce() -> bool,
    subscribed: impl FnOnce() -> bool,
) -> bool {
    selected || (keep_subscribed && (connecting() || subscribed()))
}

pub fn can_resume_parked_turn(read_only: bool, truncated: bool, active: bool) -> bool {
    !read_only && !truncated && active
}

pub fn owns_attachment<Owner: Eq>(
    original: Owner,
    current: Option<Owner>,
    matches_attachment: impl FnOnce() -> bool,
) -> bool {
    current == Some(original) && matches_attachment()
}

pub fn include_search_row<Search: Eq>(
    row_search: Option<Search>,
    displayed_search: Option<Search>,
    renaming: bool,
) -> bool {
    row_search.is_none() || row_search == displayed_search || renaming
}
