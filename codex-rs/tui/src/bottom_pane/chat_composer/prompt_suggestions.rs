// [ag] The composer accepts suggestions by key or tap.
//! Drafts hide both progress and completed suggestions until the composer is empty.

use super::*;
use crate::prompt_suggestions::PromptSuggestion;
use crate::prompt_suggestions::SuggestionRequest;

impl ChatComposer {
    pub(crate) fn set_prompt_suggestion(&mut self, request: SuggestionRequest) {
        self.prompt_suggestion = Some(PromptSuggestion {
            request,
            text: None,
        });
    }

    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.prompt_suggestion
            .as_ref()
            .is_some_and(|suggestion| !suggestion.request.cancellation.is_cancelled())
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        if let Some(suggestion) = self.prompt_suggestion.take() {
            suggestion.request.cancellation.cancel();
        }
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.prompt_suggestion = None;
    }

    pub(crate) fn apply_prompt_suggestion(
        &mut self,
        request: &SuggestionRequest,
        text: Option<String>,
    ) {
        if let Some(suggestion) = &mut self.prompt_suggestion
            && suggestion.request.id == request.id
            && !request.cancellation.is_cancelled()
        {
            suggestion.text = text;
            if suggestion.text.is_none() {
                self.clear_prompt_suggestion();
            }
        }
    }

    fn visible_suggestion_state(&self) -> Option<&PromptSuggestion> {
        let suggestion = self.prompt_suggestion.as_ref()?;
        (self.has_focus
            && self.sparkle.terminal_focused
            && self.draft.input_enabled
            && !self.draft.is_bash_mode
            && !self.blocks_direct_input
            && (!self.is_task_running || self.mcp_startup_only)
            && !self.queue_submissions
            && self.is_empty()
            && !self.popup_active()
            && !self.is_in_paste_burst()
            && !suggestion.request.cancellation.is_cancelled())
        .then_some(suggestion)
    }

    pub(super) fn visible_prompt_suggestion(&self) -> Option<&str> {
        self.visible_suggestion_state()?.text.as_deref()
    }

    pub(super) fn prompt_suggestion_lines(
        &self,
        width: u16,
        options: ComposerRenderOptions<'_>,
    ) -> Option<Vec<Line<'static>>> {
        if options.unfocused || options.footer.is_some_and(|footer| footer.is_interactive) {
            return None;
        }
        // Only the renderer sees the pending label. Keys and taps require actual text.
        let suggestion = self.visible_suggestion_state()?;
        let text = match suggestion.text.as_deref() {
            Some(text) => text,
            None if suggestion
                .request
                .generating
                .load(std::sync::atomic::Ordering::Relaxed) =>
            {
                "Generating suggestion…"
            }
            None => return None,
        };
        Some(
            textwrap::wrap(text, usize::from(width.max(1)))
                .into_iter()
                .map(|line| Line::from(line.into_owned().dim()))
                .collect(),
        )
    }

    pub(super) fn handle_prompt_suggestion_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers != KeyModifiers::NONE {
            return false;
        }
        if key.code == KeyCode::Esc
            && self.has_prompt_suggestion()
            && let Some(suggestion) = &self.prompt_suggestion
        {
            self.app_event_tx.send(AppEvent::DismissPromptSuggestion(
                suggestion.request.clone(),
            ));
            self.clear_prompt_suggestion();
            return true;
        }
        if key.kind == KeyEventKind::Press
            && self
                .prompt_suggestion
                .as_ref()
                .is_some_and(|suggestion| suggestion.request.keys.accepts(key.code))
            && !self
                .suggestion_reserved
                .get(&key.code)
                .is_some_and(|reserved| {
                    [
                        KeymapContext::Editor,
                        KeymapContext::VimNormal,
                        KeymapContext::Composer,
                    ]
                    .into_iter()
                    .any(|context| {
                        reserved.contains(context) && self.keymap_contexts().contains(context)
                    })
                })
            && self.accept_visible_prompt_suggestion()
        {
            self.suggestion_accepted = Some(key.code);
            return true;
        }
        false
    }

    pub(super) fn accept_visible_prompt_suggestion(&mut self) -> bool {
        let Some(text) = self.visible_prompt_suggestion().map(str::to_owned) else {
            return false;
        };
        self.insert_str(&text);
        true
    }

    pub(super) fn update_suggestion_bindings(&mut self, keymap: &RuntimeKeymap) {
        self.suggestion_reserved.clear();
        for action in crate::keymap::keymap_action_ids() {
            if !matches!(
                action.context,
                KeymapContext::Editor | KeymapContext::VimNormal | KeymapContext::Composer
            ) {
                continue;
            }
            let Some(bindings) = crate::keymap::bindings_for_action(
                keymap,
                action.context.config_name(),
                action.action,
            ) else {
                continue;
            };
            for code in [KeyCode::Tab, KeyCode::Char(' '), KeyCode::Right] {
                if !bindings.is_pressed(code.into()) {
                    continue;
                }
                // Queue and move-right cannot change an empty draft.
                if matches!(
                    (action.context, action.action, code),
                    (KeymapContext::Composer, "queue", KeyCode::Tab)
                        | (
                            KeymapContext::Editor | KeymapContext::VimNormal,
                            "move_right",
                            KeyCode::Right
                        )
                ) {
                    continue;
                }
                let reserved = self.suggestion_reserved.entry(code).or_default();
                *reserved = reserved.with(action.context);
            }
        }
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
