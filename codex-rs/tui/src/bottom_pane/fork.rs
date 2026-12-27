//! [ag] Fork state in the bottom pane: suggestions, stashed drafts, and forms saved for a CLI restart.

use super::BottomPane;
use super::BottomPaneView;
use super::ComposerDraft;
use super::mcp_server_elicitation;
use super::request_user_input;
use codex_app_server_protocol::McpCommand;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

/// Only the local terminal knows what the user has typed into an open form.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum RestartForm {
    Questions(request_user_input::SavedForm),
    Mcp(mcp_server_elicitation::SavedForm),
}

impl std::fmt::Debug for RestartForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestartForm").finish_non_exhaustive()
    }
}

impl BottomPane {
    /// Return whether this Up key would leave the first line of the draft.
    pub(crate) fn moves_above_first_line(&self, key: KeyEvent) -> bool {
        !self.shortcut_overlay_visible() && self.composer.moves_above_first_line(key)
    }

    pub(super) fn update_empty_queue_hints(&self) {
        let empty = self.composer_is_empty()
            && !self.is_in_paste_burst()
            && self.no_modal_or_popup_active()
            && !self.shortcut_overlay_visible();
        self.pending_input_preview
            .queue_hints
            .empty_composer
            .set(empty);
    }

    pub(crate) fn set_queue_hints(&mut self, take_back: bool, send_now: bool, edit_last: bool) {
        let hints = &mut self.pending_input_preview.queue_hints;
        hints.can_take_back = take_back;
        hints.can_send_now = send_now;
        hints.can_edit_last = edit_last;
    }

    pub(crate) fn submit_draft(&mut self, queue: bool) -> super::InputResult {
        let result = self.composer.submit_draft(queue);
        self.request_redraw();
        result
    }

    /// Escape cancels a visible suggestion before it interrupts a turn.
    pub(super) fn suggestion_owns_escape(&self, key: KeyEvent) -> bool {
        key.code == KeyCode::Esc
            && (self.has_manual_suggestion()
                || (self.composer.fork.mcp_startup_only && self.has_prompt_suggestion()))
    }

    // [ag] The dollar picker lists commands from the active thread's MCP servers.
    pub(crate) fn set_mcp_commands(&mut self, commands: Vec<McpCommand>) {
        self.composer.set_mcp_commands(commands);
        self.request_redraw();
    }

    pub(crate) fn mcp_commands(&self) -> &[McpCommand] {
        self.composer.mcp_commands()
    }

    pub(crate) fn has_stashed_draft(&self) -> bool {
        self.composer.fork.stashed_draft.is_some()
    }

    pub(crate) fn stashed_draft(&self) -> Option<ComposerDraft> {
        self.composer.fork.stashed_draft.clone()
    }

    pub(crate) fn set_stashed_draft(&mut self, draft: Option<ComposerDraft>) {
        self.composer.fork.stashed_draft = draft;
    }

    pub(crate) fn set_generating_title(&mut self, active: bool) {
        if self.composer.fork.generating_title != active {
            self.composer.fork.generating_title = active;
            self.request_redraw();
        }
    }

    pub(crate) fn is_generating_title(&self) -> bool {
        self.composer.fork.generating_title
    }

    // [ag] Let the chat widget manage composer suggestions.
    pub(crate) fn set_prompt_suggestion(
        &mut self,
        request: crate::prompt_suggestions::SuggestionRequest,
    ) {
        self.composer.set_prompt_suggestion(request);
        self.request_redraw();
    }

    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.composer.has_prompt_suggestion()
    }

    pub(crate) fn has_manual_suggestion(&self) -> bool {
        self.composer.has_manual_suggestion()
    }

    // [ag] Tool startup can overlap suggestion generation before a user turn.
    pub(crate) fn set_mcp_startup_only(&mut self) {
        self.composer.fork.mcp_startup_only = true;
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        self.composer.clear_prompt_suggestion();
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.composer.detach_prompt_suggestion();
    }

    pub(crate) fn apply_prompt_suggestion(
        &mut self,
        request: &crate::prompt_suggestions::SuggestionRequest,
        text: Option<String>,
    ) {
        self.composer.apply_prompt_suggestion(request, text);
        self.request_redraw();
    }

    /// Preserve the correct highlighted row when a search uses its own flat list.
    pub(crate) fn selection_state_for_present_view(
        &self,
        view_id: &'static str,
    ) -> Option<(Option<usize>, bool)> {
        let view = self
            .view_stack
            .iter()
            .rfind(|view| view.view_id() == Some(view_id))?;
        Some((
            view.selected_index(),
            view.search_query().is_some_and(|q| !q.is_empty()),
        ))
    }

    pub(crate) fn restart_forms(&self) -> Vec<RestartForm> {
        self.restart_forms
            .iter()
            .cloned()
            .chain(
                self.delayed_user_input
                    .as_ref()
                    .and_then(|view| view.restart_form()),
            )
            .chain(
                self.view_stack
                    .iter()
                    .filter_map(|view| view.restart_form()),
            )
            .collect()
    }

    pub(crate) fn restore_restart_forms(&mut self, mut forms: Vec<RestartForm>) {
        for view in &mut self.view_stack {
            forms.retain(|form| !view.restore_restart_form(form));
        }
        self.restart_forms = forms;
    }

    // [ag] Local edits stay in memory until a matching request reopens.
    pub(crate) fn can_restart_with_draft(&self) -> bool {
        self.warnings_view.is_none()
            && self
                .delayed_user_input
                .as_ref()
                .is_none_or(|view| view.can_replay_after_restart())
            && self.questions.as_ref().is_none_or(|questions| {
                questions.submission.is_none() && !questions.composer.is_in_paste_burst()
            })
            && !self.key_chord_pending
            && !self.composer.is_in_paste_burst()
            && !self.composer.query_active()
            && self
                .view_stack
                .iter()
                .all(|view| !view.is_in_paste_burst() && view.can_replay_after_restart())
    }

    // [ag] Only the top view can register a selectable panel.
    pub(crate) fn selectable_view_area(&self) -> Option<Rect> {
        if self.warnings_active() {
            return None;
        }
        self.active_view()?.selectable_area()
    }

    pub(crate) fn handle_rendered_mouse(&mut self, mouse: crossterm::event::MouseEvent) {
        if let Some(view) = self.view_stack.last_mut() {
            view.handle_rendered_mouse(mouse);
        }
    }
}
