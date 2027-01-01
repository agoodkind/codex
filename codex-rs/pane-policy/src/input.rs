//! [ag] Resolve keyboard ownership before the terminal updates the focused view.

pub fn update_blocks_composer(
    updating: bool,
    disconnected: bool,
    active_view: bool,
    questions_expanded: bool,
) -> bool {
    // Offline chats keep a draft editor until the writer reconnects.
    updating && !disconnected && !active_view && !questions_expanded
}

pub struct TranscriptInput {
    pub owned_screen: bool,
    pub overlay: bool,
    pub sidebar_chooser: bool,
    pub modal_or_popup: bool,
    pub selection_chord: bool,
    pub workspace_center: bool,
}

impl TranscriptInput {
    pub fn owns_key(
        &self,
        overlay_owns_key: impl FnOnce() -> bool,
        content_owns_key: impl FnOnce() -> bool,
    ) -> bool {
        !self.selection_chord
            && !self.workspace_center
            && (overlay_owns_key()
                || (self.owned_screen
                    && !self.overlay
                    && !self.sidebar_chooser
                    && !self.modal_or_popup
                    && content_owns_key()))
    }
}

pub fn agent_navigation(
    overlay: bool,
    modal_or_popup: bool,
    empty_draft: impl FnOnce() -> bool,
) -> bool {
    !overlay && !modal_or_popup && empty_draft()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Escape {
    Backtrack,
    RejectSideChat,
    Forward,
}

pub struct ComposerEscape {
    pub side_chat: bool,
    pub blocked: bool,
    pub suggestion: bool,
    pub shortcut_overlay: bool,
    pub normal_mode: bool,
    pub empty: bool,
    pub vim_insert: bool,
}

impl ComposerEscape {
    pub fn action(&self) -> Escape {
        if self.suggestion
            || self.shortcut_overlay
            || !self.normal_mode
            || !self.empty
            || self.vim_insert
        {
            Escape::Forward
        } else if self.side_chat {
            Escape::RejectSideChat
        } else if self.blocked {
            Escape::Forward
        } else {
            Escape::Backtrack
        }
    }
}

#[cfg(test)]
mod tests;
