// [ag] The composer accepts suggestions by key or tap.
//! Drafts hide both progress and completed suggestions until the composer is empty.

use super::*;
use crate::prompt_suggestions::PromptSuggestion;
use crate::prompt_suggestions::SuggestionRequest;

enum ComposerHint<'a> {
    GeneratingTitle,
    GeneratingSuggestion,
    Suggestion(&'a str),
}

impl ChatComposer {
    pub(crate) fn set_prompt_suggestion(&mut self, request: SuggestionRequest) {
        if request.manual {
            if self
                .fork
                .prompt_suggestion
                .as_ref()
                .is_some_and(|previous| previous.text.is_none())
            {
                self.clear_prompt_suggestion();
            } else {
                self.cancel_manual_suggestion();
            }
            self.fork.manual_suggestion = Some(Box::new(PromptSuggestion {
                request,
                text: None,
            }));
            return;
        }
        self.fork.prompt_suggestion = Some(PromptSuggestion {
            request,
            text: None,
        });
    }

    fn active_suggestion(&self) -> Option<&PromptSuggestion> {
        self.fork
            .manual_suggestion
            .as_deref()
            .into_iter()
            .chain(self.fork.prompt_suggestion.as_ref())
            .find(|suggestion| !suggestion.request.cancellation.is_cancelled())
    }

    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.active_suggestion().is_some()
    }

    pub(crate) fn has_manual_suggestion(&self) -> bool {
        self.active_suggestion()
            .is_some_and(|suggestion| suggestion.request.manual)
    }

    pub(super) fn cancel_manual_suggestion(&mut self) {
        if let Some(suggestion) = self.fork.manual_suggestion.take() {
            suggestion.request.cancellation.cancel();
        }
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        self.cancel_manual_suggestion();
        if let Some(suggestion) = self.fork.prompt_suggestion.take() {
            suggestion.request.cancellation.cancel();
        }
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.cancel_manual_suggestion();
        self.fork.prompt_suggestion = None;
    }

    pub(crate) fn apply_prompt_suggestion(
        &mut self,
        request: &SuggestionRequest,
        text: Option<String>,
    ) {
        if request.manual {
            if self
                .fork
                .manual_suggestion
                .as_deref()
                .is_some_and(|pending| pending.request.id == request.id)
            {
                self.fork.manual_suggestion = None;
                if let Some(text) = text
                    && !request.cancellation.is_cancelled()
                    && self.is_empty()
                    && !self.is_in_paste_burst()
                {
                    self.insert_str(&text);
                }
            }
            return;
        }
        if let Some(suggestion) = &mut self.fork.prompt_suggestion
            && suggestion.request.id == request.id
            && !request.cancellation.is_cancelled()
        {
            suggestion.text = text;
            if suggestion.text.is_none() {
                self.clear_prompt_suggestion();
            }
        }
    }

    fn visible_hint(&self) -> Option<ComposerHint<'_>> {
        if !self.has_focus
            || !self.sparkle.terminal_focused
            || !self.draft.input_enabled
            || self.draft.is_bash_mode
            || self.blocks_direct_input
            || !self.is_empty()
            || self.popup_active()
            || self.is_in_paste_burst()
        {
            return None;
        }
        if self.fork.generating_title {
            return Some(ComposerHint::GeneratingTitle);
        }
        let suggestion = self.active_suggestion()?;
        if !suggestion.request.manual
            && (self.fork.stashed_draft.is_some()
                || (self.is_task_running && !self.fork.mcp_startup_only)
                || self.queue_submissions)
        {
            return None;
        }
        if let Some(text) = suggestion.text.as_deref() {
            return Some(ComposerHint::Suggestion(text));
        }
        suggestion
            .request
            .generating
            .load(std::sync::atomic::Ordering::Relaxed)
            .then_some(ComposerHint::GeneratingSuggestion)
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
            && !self.fork.generating_title
            && self.has_prompt_suggestion()
            && let Some(suggestion) = &self.fork.prompt_suggestion
        {
            self.app_event_tx.send(AppEvent::DismissPromptSuggestion(
                suggestion.request.clone(),
            ));
            self.clear_prompt_suggestion();
            return true;
        }
        if key.kind == KeyEventKind::Press
            && self
                .fork
                .prompt_suggestion
                .as_ref()
                .is_some_and(|suggestion| suggestion.request.keys.accepts(key.code))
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
            self.fork.suggestion_accepted = Some(key.code);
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
