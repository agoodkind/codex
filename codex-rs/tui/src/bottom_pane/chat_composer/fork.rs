//! [ag] Fork behavior in the composer.
//!
//! Ctrl+S stashes the complete draft for this chat without submitting it or adding it to
//! history. Only an empty composer can restore the stash. History search handles Ctrl+S first.
//! Stashing requests a fresh suggestion when the chat becomes idle.
//! The composer shows progress while Codex generates a visible suggestion.
//! While `/rename` generates a title, the empty composer shows its progress in place of the
//! suggestion. Keys and taps cannot accept the hidden suggestion.
//! The user accepts automatic suggestions by key or tap. `/suggest` inserts its own result as an
//! unsent draft. Typing, pasting, or pressing Escape cancels a pending manual request.
//! Clearing the draft reveals any earlier automatic suggestion.
//!
//! The `$` popup also lists MCP prompts and skills. The composer binds
//! `$server:name` to the selected MCP entry for submission and history recall.
//!
//! The composer keeps suggestions separate from draft text.
//! An empty composer shows the suggestion in dim text. Typing hides it until the draft
//! is empty again. Accepting copies the text into the draft. Escape cancels
//! even a pending suggestion. Popups, Vim Escape, attachments, and paste bursts take precedence.
//! MCP startup hides a suggestion temporarily. A new turn cancels it.
//! Interactive transcript footers hide the suggestion and its reserved height until editing resumes.

use super::*;
use codex_app_server_protocol::McpCommand;
use codex_prompt_suggestions::ComposerSuggestions;
use codex_prompt_suggestions::RepeatGuard;

#[derive(Default)]
pub(in crate::bottom_pane) struct ForkState {
    pub(in crate::bottom_pane) generating_title: bool,
    pub(super) suggestions: ComposerSuggestions,
    pub(in crate::bottom_pane) mcp_startup_only: bool,
    // Tap targets for the visible suggestion.
    pub(super) suggestion_rows: std::cell::RefCell<Vec<Rect>>,
    pub(super) suggestion_reserved: HashMap<KeyCode, KeymapContextSet>,
    pub(super) suggestion_repeat: RepeatGuard,
    // Only the main composer receives a thread's MCP catalog.
    pub(super) mcp_commands: Option<Vec<McpCommand>>,
    pub(in crate::bottom_pane) stashed_draft: Option<ComposerDraft>,
    pub(in crate::bottom_pane) refresh_after_stash: bool,
}

impl ForkState {
    pub(super) fn release_key(&mut self, key: KeyEvent) {
        self.suggestion_repeat
            .release(crate::prompt_suggestions::accept_key(key.code));
    }

    pub(super) fn ignores_repeat(&mut self, key: KeyEvent) -> bool {
        let unmodified =
            crate::prompt_suggestions::accept_key(key.code).filter(|_| key.modifiers.is_empty());
        self.suggestion_repeat
            .suppress(unmodified, key.kind == KeyEventKind::Repeat)
    }
}

impl ChatComposer {
    /// [ag] Integrate an asynchronous response to an Up/Down lookup.
    pub(crate) fn on_thread_history_response(
        &mut self,
        thread_id: ThreadId,
        log_id: u64,
        entries: Option<Vec<(usize, String)>>,
    ) -> bool {
        let response =
            self.history
                .on_thread_entries_response(thread_id, log_id, entries, &self.app_event_tx);
        self.apply_history_response(response)
    }

    /// Remove the attached element, leaving typed text that resembles its label intact.
    pub(in crate::bottom_pane) fn remove_draft_image(
        &mut self,
        image: &crate::bottom_pane::LocalImageAttachment,
    ) -> bool {
        self.flush_pending_paste_burst();
        if !self.attachments.local_images.contains(image) {
            return false;
        }
        let textarea = &self.draft.textarea;
        let Some(mut range) = textarea
            .text_element_ranges()
            .find(|range| textarea.text()[(*range).clone()] == image.placeholder)
            .cloned()
        else {
            return false;
        };
        // Drop the space added by path paste unless it separates two words.
        let left = &textarea.text()[..range.start];
        let right = &textarea.text()[range.end..];
        if right.starts_with(' ')
            && (left.is_empty() || left.ends_with(char::is_whitespace) || right == " ")
        {
            range.end += 1;
        }
        let started = self.begin_direct_edit();
        let before = self.draft.textarea.element_payloads();
        self.draft.textarea.replace_range(range, "");
        self.reconcile_deleted_elements(before);
        self.draft.textarea_state.get_mut().follow_cursor();
        self.sync_popups();
        if started {
            self.finish_edit();
        }
        true
    }

    pub(super) fn new_chat_query(&self, query: &str) -> bool {
        !matches!(self.popups.active, ActivePopup::MentionV2(_))
            || self.popups.current_file_query.as_deref() != Some(query)
    }

    // An empty file query also cancels a search. Keep it only while browsing recent chats.
    pub(super) fn start_recent_chat_search(&mut self) {
        if self.new_chat_query("") {
            self.app_event_tx
                .send(AppEvent::StartFileSearch(String::new()));
            self.popups.current_file_query = Some(String::new());
        }
    }

    pub(super) fn cancel_chat_search(&mut self) {
        if matches!(self.popups.active, ActivePopup::MentionV2(_))
            && self.popups.current_file_query.take().is_some()
        {
            self.app_event_tx
                .send(AppEvent::StartFileSearch(String::new()));
        }
    }

    pub(in crate::bottom_pane) fn chat_search_open(&self, query: &str) -> bool {
        self.task_mentions_enabled() && !self.new_chat_query(query)
    }

    pub(in crate::bottom_pane) fn set_chat_search_status(
        &mut self,
        status: crate::task_mentions::ChatSearchStatus,
    ) {
        if let ActivePopup::MentionV2(popup) = &mut self.popups.active {
            popup.set_chat_search_status(status);
        }
    }

    /// Return whether this Up key would leave the first line of the draft.
    pub(in crate::bottom_pane) fn moves_above_first_line(&self, key: KeyEvent) -> bool {
        let textarea = &self.draft.textarea;
        let up = if textarea.is_vim_normal_mode() {
            !textarea.is_vim_operator_pending() && self.keymap.vim_normal.move_up.is_pressed(key)
        } else {
            self.keymap.editor.move_up.is_pressed(key)
        };
        up && !self.is_in_paste_burst()
            && textarea.mouse_selection_range().is_none()
            && textarea.cursor_on_first_line()
    }

    pub(in crate::bottom_pane) fn submit_draft(&mut self, queue: bool) -> InputResult {
        self.flush_pending_input();
        self.handle_submission(queue).0
    }

    /// A paste burst can buffer the first character before the textarea changes.
    pub(super) fn cancel_suggestion_for_typing(&mut self) {
        if self.fork.suggestions.pending_manual() && (!self.is_empty() || self.is_in_paste_burst())
        {
            self.cancel_manual_suggestion();
        }
    }

    pub(super) fn stash_key_matches(&self, key: KeyEvent) -> bool {
        self.config.stash_enabled
            && !(self.blocks_direct_input)
            && self.keymap.composer.stash.is_pressed(key)
    }

    pub(super) fn handle_stash_key(&mut self, key: KeyEvent) -> bool {
        if !self.config.stash_enabled
            || self.blocks_direct_input
            || !self.keymap.composer.stash.is_pressed(key)
        {
            return false;
        }
        if key.kind == KeyEventKind::Press {
            self.toggle_stash();
        }
        true
    }

    /// Refresh only when the user opens the dollar picker.
    pub(super) fn refresh_mcp_commands(&self, previous: Option<char>) {
        if self.fork.mcp_commands.is_some()
            && self.popups.active_plugin_query == Some('$')
            && previous != Some('$')
        {
            self.app_event_tx.send(AppEvent::RefreshMcpCommands);
        }
    }

    /// Draw pending progress or the finished suggestion. Only completed text accepts taps.
    pub(super) fn render_prompt_suggestion(
        &self,
        area: Rect,
        buf: &mut Buffer,
        options: ComposerRenderOptions<'_>,
    ) -> bool {
        self.fork.suggestion_rows.borrow_mut().clear();
        let Some(lines) = self.prompt_suggestion_lines(area.width, options) else {
            return false;
        };
        if self.visible_prompt_suggestion().is_some() {
            self.fork
                .suggestion_rows
                .borrow_mut()
                .extend(lines.iter().zip(area.rows()).map(|(line, mut row)| {
                    row.width = row.width.min(line.width() as u16);
                    row
                }));
        }
        Paragraph::new(lines).render(area, buf);
        true
    }

    /// Keep the stash separate from recall and from the next draft's undo history.
    pub(in crate::bottom_pane) fn toggle_stash(&mut self) {
        self.flush_pending_input();
        if self.guard_pending_image() {
            return;
        }
        use codex_input_dispatch::waiting::StashAction;

        let draft = match codex_input_dispatch::waiting::stash_action(
            self.is_empty(),
            self.fork.stashed_draft.is_some(),
        ) {
            StashAction::Nothing => return,
            StashAction::Restore => {
                let Some(draft) = self.fork.stashed_draft.take() else {
                    return;
                };
                draft
            }
            StashAction::KeepBoth => {
                self.show_footer_flash(
                    Line::from("Send or clear the current draft before restoring."),
                    Duration::from_secs(3),
                );
                return;
            }
            StashAction::Stash => {
                self.fork.stashed_draft = Some(self.snapshot_draft());
                self.clear_prompt_suggestion();
                self.fork.refresh_after_stash = true;
                ComposerDraft::default()
            }
        };
        self.history.reset_navigation();
        self.footer.mode = reset_mode_after_activity(self.footer.mode);
        self.restore_draft(draft);
    }

    pub(super) fn empty_placeholder(&self) -> &str {
        if self.fork.stashed_draft.is_some() && self.is_empty() && !self.blocks_direct_input {
            "1 message stashed"
        } else {
            &self.placeholder_text
        }
    }

    pub(super) fn can_bind_mention(mention: &MentionItem) -> bool {
        mention.path.as_deref().is_some_and(|path| {
            crate::mention_codec::is_mcp_command_path(path)
                || Self::mention_token_from_insert_text(&mention.insert_text).is_some()
        })
    }
}

#[cfg(test)]
mod tests;
