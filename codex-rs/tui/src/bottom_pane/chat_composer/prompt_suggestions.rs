// [ag] The composer accepts suggestions by key or tap.
//! Drafts hide both progress and completed suggestions until the composer is empty.

use super::*;
use crate::prompt_suggestions::SuggestionRequest;
use codex_prompt_suggestions::ComposerHint;

impl ChatComposer {
    pub(crate) fn set_prompt_suggestion(&mut self, request: SuggestionRequest) {
        self.fork.suggestions.set_prompt_suggestion(request);
    }

    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.fork.suggestions.has_prompt_suggestion()
    }

    pub(crate) fn has_manual_suggestion(&self) -> bool {
        self.fork.suggestions.has_manual_suggestion()
    }

    pub(super) fn cancel_manual_on_escape(&mut self, key: KeyEvent) -> bool {
        if !key_hint::plain(KeyCode::Esc).is_press(key) || !self.has_manual_suggestion() {
            return false;
        }
        self.cancel_manual_suggestion();
        true
    }

    pub(super) fn cancel_manual_suggestion(&mut self) {
        self.fork.suggestions.cancel_manual_suggestion();
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        self.fork.suggestions.clear_prompt_suggestion();
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.fork.suggestions.detach_prompt_suggestion();
    }

    pub(crate) fn apply_prompt_suggestion(
        &mut self,
        request: &SuggestionRequest,
        text: Option<String>,
    ) {
        if let Some(draft) = self.fork.suggestions.apply(request, text)
            && self.is_empty()
            && !self.is_in_paste_burst()
        {
            self.insert_str(&draft);
        }
    }

    fn visible_hint(&self) -> Option<ComposerHint<'_>> {
        let visibility = codex_suggestion_input::Visibility {
            focused: self.has_focus,
            terminal_focused: self.sparkle.terminal_focused,
            input_enabled: self.draft.input_enabled,
            bash_mode: self.draft.is_bash_mode,
            blocked: self.blocks_direct_input,
            empty: self.is_empty(),
            popup_active: self.popup_active(),
            paste_active: self.is_in_paste_burst(),
        };
        if !visibility.visible() {
            return None;
        }

        let hide_automatic = codex_suggestion_input::hide_automatic(
            self.is_task_running,
            self.fork.mcp_startup_only,
            self.queue_submissions,
        );
        self.fork
            .suggestions
            .hint(self.fork.generating_title, hide_automatic)
    }

    pub(super) fn visible_prompt_suggestion(&self) -> Option<&str> {
        match self.visible_hint()? {
            ComposerHint::Suggestion(text) => Some(text),
            ComposerHint::GeneratingTitle | ComposerHint::GeneratingSuggestion => None,
        }
    }

    pub(super) fn prompt_suggestion_lines(
        &self,
        width: u16,
        options: ComposerRenderOptions<'_>,
    ) -> Option<Vec<Line<'static>>> {
        if options.unfocused || options.footer.is_some_and(TranscriptFooter::is_interactive) {
            return None;
        }
        // Only the renderer sees the pending label. Keys and taps require actual text.
        let text = match self.visible_hint()? {
            ComposerHint::GeneratingTitle => "Generating title…",
            ComposerHint::GeneratingSuggestion => "Generating suggestion…",
            ComposerHint::Suggestion(text) => text,
        };
        let text = if self.fork.stashed_draft.is_some() {
            std::borrow::Cow::Owned(format!("1 message stashed · {text}"))
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        Some(
            textwrap::wrap(text.as_ref(), usize::from(width.max(1)))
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
            && !self.fork.generating_title
            && self.has_prompt_suggestion()
            && let Some(request) = self.fork.suggestions.automatic()
        {
            self.app_event_tx
                .send(AppEvent::DismissPromptSuggestion(request.clone()));
            self.clear_prompt_suggestion();
            return true;
        }
        if key.kind == KeyEventKind::Press
            && let Some(accepted) = crate::prompt_suggestions::accept_key(key.code)
            && self
                .fork
                .suggestions
                .automatic()
                .is_some_and(|suggestion| suggestion.keys.accepts(accepted))
            && !self
                .fork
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
            self.fork.suggestion_repeat.accept(accepted);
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
        self.fork.suggestion_reserved.clear();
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
                let reserved = self.fork.suggestion_reserved.entry(code).or_default();
                *reserved = reserved.with(action.context);
            }
        }
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
