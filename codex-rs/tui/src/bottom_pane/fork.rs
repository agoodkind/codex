//! [ag] Fork state in the bottom pane: suggestions, stashed drafts, and forms saved for a CLI restart.

use super::BottomPane;
use super::BottomPaneView;
use super::ComposerDraft;
use super::SelectionViewParams;
use super::mcp_server_elicitation;
use super::request_user_input;
use crate::keymap::KeymapContext;
use crate::keymap::RuntimeKeymap;
use crate::render::renderable::FlexRenderable;
use crate::render::renderable::Renderable;
use crate::render::renderable::RenderableItem;
use crate::status_indicator_widget::StatusIndicator;
use codex_app_server_protocol::McpCommand;
use codex_config::types::ReasoningStatusMode;
use codex_pane_policy::QueueActions;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

/// Only the local terminal knows what the user has typed into an open form.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum RestartForm {
    Plan {
        turn: Option<String>,
        markdown: Option<String>,
        selected: usize,
    },
    Questions(request_user_input::SavedForm),
    Mcp(mcp_server_elicitation::SavedForm),
}

impl std::fmt::Debug for RestartForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestartForm").finish_non_exhaustive()
    }
}

impl super::BottomPane {
    pub(crate) fn question_panel_visible(&self) -> bool {
        self.active_view().map_or_else(
            || {
                self.questions
                    .as_ref()
                    .is_some_and(|questions| questions.expanded)
            },
            |view| view.is_question_panel(),
        )
    }
}

/// Stop hints and update notices each reserve a fixed row above the composer.
pub(super) fn push_notice<'a>(
    column: &mut FlexRenderable<'a>,
    notice: Option<impl Renderable + 'a>,
) -> bool {
    let Some(notice) = notice else {
        return false;
    };
    column.push(0, RenderableItem::Owned(Box::new(notice)));
    true
}

impl BottomPane {
    pub(super) fn update_activity(&self) -> Option<ratatui::widgets::Paragraph<'static>> {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        return crate::chatwidget::update_activity(&self.frame_requester);
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        None
    }

    pub(crate) fn remove_draft_image(&mut self, image: &super::LocalImageAttachment) -> bool {
        if !self.composer.remove_draft_image(image) {
            return false;
        }
        self.record_composer_activity_at(std::time::Instant::now());
        true
    }

    pub(crate) fn chat_search_open(&self, query: &str) -> bool {
        self.composer.chat_search_open(query)
    }

    pub(crate) fn set_chat_search_status(
        &mut self,
        status: crate::task_mentions::ChatSearchStatus,
    ) {
        self.composer.set_chat_search_status(status);
    }

    /// Choose the visible row without changing the interrupt binding or the session status.
    pub(super) fn reasoning_status_row(
        &self,
        mode: ReasoningStatusMode,
        in_panel: bool,
    ) -> (Option<StatusIndicator<'_>>, Option<Line<'static>>) {
        let Some(row) = self.status_widget() else {
            return (None, None);
        };
        let mut status = row.with_timer(&self.status_timer);
        if in_panel {
            status = status.without_interrupt_hint();
        } else {
            status = status.with_insert_escape(
                self.composer_should_handle_vim_insert_escape(KeyCode::Esc.into()),
            );
            status.interrupt_binding = status
                .interrupt_binding
                .filter(|key| self.composer.can_show_interrupt_hint(*key));
        }
        match mode {
            ReasoningStatusMode::Preview => (Some(status), None),
            ReasoningStatusMode::Working => {
                status.show_working = true;
                (Some(status), None)
            }
            ReasoningStatusMode::Hint => {
                let hint = status
                    .interrupt_shortcut()
                    .filter(|_| self.pending_input_preview.pending_steers.is_empty())
                    .map(|mut spans| {
                        spans.push(" to stop".dim());
                        Line::from(spans)
                    });
                (None, hint)
            }
            ReasoningStatusMode::Hidden => (None, None),
        }
    }

    /// Return whether this Up key would leave the first line of the draft.
    pub(crate) fn moves_above_first_line(&self, key: KeyEvent) -> bool {
        !self.shortcut_overlay_visible() && self.composer.moves_above_first_line(key)
    }

    pub(super) fn set_queue_bindings(&mut self, keymap: &RuntimeKeymap) {
        let hints = &mut self.pending_input_preview.queue_hints;
        hints.take_back = keymap.primary_hint(KeymapContext::Editor, "move_up");
        hints.send_now = keymap.primary_hint(KeymapContext::Chat, "send_queued_now");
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

    pub(crate) fn set_queue_hints(
        &mut self,
        take_back: bool,
        send_now: bool,
        edit_last: bool,
        steer: bool,
        interrupt_steers: bool,
    ) {
        self.pending_input_preview.queue_hints.interrupt_steers = interrupt_steers;
        self.pending_input_preview.queue_hints.actions = QueueActions {
            take_back,
            send_now,
            edit_last,
            steer,
        };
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

    pub(crate) fn restore_stash_after_send(&mut self) {
        if self.has_stashed_draft()
            && self.composer.is_empty()
            && !self.composer.is_in_paste_burst()
        {
            self.composer.toggle_stash();
            self.request_redraw();
        }
    }

    pub(crate) fn stash_refresh_pending(&self) -> bool {
        self.composer.fork.refresh_after_stash
    }

    pub(crate) fn take_stash_refresh(&mut self) -> bool {
        std::mem::take(&mut self.composer.fork.refresh_after_stash)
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

    pub(super) fn preserve_search(
        &self,
        index: usize,
        view_id: &str,
        params: &mut SelectionViewParams,
    ) {
        codex_pane_policy::refresh_search(
            view_id,
            params.is_searchable,
            &mut params.initial_search_query,
            || self.view_stack[index].search_query(),
        );
    }

    /// A server details view can cover the menu during a background refresh.
    pub(crate) fn present_tab(&self, view_id: &'static str) -> Option<&str> {
        self.view_stack
            .iter()
            .rfind(|view| view.view_id() == Some(view_id))?
            .active_tab_id()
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
        if let Some(view) = self.delayed_user_input.as_mut() {
            forms.retain(|form| !view.restore_restart_form(form));
        }
        for view in &mut self.view_stack {
            forms.retain(|form| !view.restore_restart_form(form));
        }
        self.restart_forms = forms;
    }

    // [ag] Local edits stay in memory until a matching request reopens.
    pub(crate) fn can_restart_with_draft(&self) -> bool {
        let readiness = codex_restart_policy::EditorReadiness {
            warnings_open: self.warnings_view.is_some(),
            delayed_form_replayable: self
                .delayed_user_input
                .as_ref()
                .is_none_or(|view| view.can_replay_after_restart()),
            questions_replayable: self.questions.as_ref().is_none_or(|questions| {
                questions.submission.is_none() && !questions.composer.is_in_paste_burst()
            }),
            key_chord_pending: self.key_chord_pending,
            paste_pending: self.composer.is_in_paste_burst(),
            query_active: self.composer.query_active(),
        };
        readiness.can_snapshot()
            && self.view_stack.iter().all(|view| {
                !view.is_in_paste_burst()
                    && (view.can_replay_after_restart()
                        || view.view_id() == Some(crate::chatwidget::PLAN_VIEW_ID))
            })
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
            if view.is_complete() {
                let completion = view.completion();
                self.pop_active_view_with_completion(completion);
                self.request_redraw();
            }
        }
    }
}
