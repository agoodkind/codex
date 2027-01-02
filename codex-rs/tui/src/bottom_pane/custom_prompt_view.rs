//! Multiline prompt editing with shared-picker presentation.
//!
//! Presentation does not change submission, paste-burst, or Vim state.

mod picker;

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Clear;
use ratatui::widgets::Paragraph;
use ratatui::widgets::StatefulWidgetRef;
use ratatui::widgets::Widget;
use std::cell::Cell;
use std::cell::RefCell;
use std::time::Instant;

use crate::key_hint;
use crate::key_hint::has_ctrl_or_alt;
use crate::keymap::KeymapContextSet;
use crate::keymap::RuntimeKeymap;
use crate::render::renderable::Renderable;

use super::CancellationEvent;
use super::bottom_pane_view::BottomPaneView;
use super::bottom_pane_view::ViewCompletion;
use super::footer::max_left_width_for_right;
use super::footer::render_context_right;
use super::paste_burst::PasteBurst;
use super::textarea::TextArea;
use super::textarea::TextAreaState;

/// Callback invoked when the user submits a custom prompt.
pub(crate) type PromptSubmitted = Box<dyn Fn(String) + Send + Sync>;

/// Minimal multi-line text input view to collect custom review instructions.
pub(crate) struct CustomPromptView {
    title: String,
    placeholder: String,
    context_label: Option<String>,
    on_submit: PromptSubmitted,
    submit_label: &'static str,
    allows_empty_submission: bool,
    preserve_whitespace: bool,
    dismiss_after_child_accept: bool,
    back_button: Option<BackButton>,

    // UI state
    textarea: TextArea,
    textarea_state: RefCell<TextAreaState>,
    paste_burst: PasteBurst,
    completion: Option<ViewCompletion>,
}

#[derive(Default)]
struct BackButton {
    area: Cell<Rect>,
    focused: bool,
}

impl CustomPromptView {
    pub(crate) fn new(
        title: String,
        placeholder: String,
        initial_text: String,
        context_label: Option<String>,
        on_submit: PromptSubmitted,
    ) -> Self {
        let mut textarea = TextArea::new();
        if !initial_text.is_empty() {
            textarea.set_text_clearing_elements(&initial_text);
            textarea.set_cursor(initial_text.len());
        }

        Self {
            title,
            placeholder,
            context_label,
            on_submit,
            submit_label: "submit",
            allows_empty_submission: false,
            preserve_whitespace: false,
            dismiss_after_child_accept: false,
            back_button: None,
            textarea,
            textarea_state: RefCell::new(TextAreaState::default()),
            paste_burst: PasteBurst::default(),
            completion: None,
        }
    }

    /// Add a Back button that accepts both taps and keyboard focus.
    pub(crate) fn with_back_button(mut self) -> Self {
        self.back_button = Some(BackButton::default());
        self
    }

    pub(crate) fn with_submit_label(mut self, label: &'static str) -> Self {
        self.submit_label = label;
        self
    }

    pub(crate) fn allow_empty(mut self) -> Self {
        self.allows_empty_submission = true;
        self
    }

    /// Keep the prompt open while its submission opens a child view.
    pub(crate) fn with_child_flow(mut self, submit_label: &'static str) -> Self {
        self.submit_label = submit_label;
        self.dismiss_after_child_accept = true;
        self
    }

    /// Submit the editor contents without trimming their surrounding whitespace.
    pub(crate) fn preserve_whitespace(mut self) -> Self {
        self.preserve_whitespace = true;
        self
    }

    /// Apply the same editor and Vim bindings used by the main composer.
    pub(crate) fn set_keymap_bindings(&mut self, keymap: &RuntimeKeymap) {
        self.textarea.set_keymap_bindings(keymap);
    }

    /// Enable Vim editing while keeping the prompt ready for immediate input.
    pub(crate) fn enable_vim_in_insert_mode(&mut self) {
        self.textarea.set_vim_enabled(/*enabled*/ true);
        self.textarea.enter_vim_insert_mode();
    }

    fn handle_key_event_at(&mut self, key_event: KeyEvent, now: Instant) {
        if let Some(button) = &mut self.back_button {
            match key_event.code {
                KeyCode::Tab | KeyCode::BackTab if !has_ctrl_or_alt(key_event.modifiers) => {
                    button.focused = !button.focused;
                    return;
                }
                KeyCode::Enter if button.focused && key_event.modifiers == KeyModifiers::NONE => {
                    self.on_ctrl_c();
                    return;
                }
                _ => {}
            }
        }
        if self.textarea.is_vim_operator_pending() {
            self.textarea.input(key_event);
            return;
        }

        match key_event {
            KeyEvent {
                code: KeyCode::Esc, ..
            } => {
                if self.textarea.should_handle_vim_insert_escape(key_event) {
                    self.textarea.input(key_event);
                    self.paste_burst.clear_after_explicit_paste();
                } else {
                    self.on_ctrl_c();
                }
            }
            KeyEvent {
                code: KeyCode::Enter,
                modifiers,
                ..
            } => {
                if self.textarea.allows_paste_burst()
                    && self.paste_burst.direct_insert_newline_should_insert(now)
                {
                    self.paste_burst.extend_window(now);
                    self.textarea.insert_str("\n");
                    return;
                }
                if modifiers == KeyModifiers::NONE {
                    let text = self.textarea.text();
                    if self.allows_empty_submission || !text.trim().is_empty() {
                        let text = if self.preserve_whitespace {
                            text.to_string()
                        } else {
                            text.trim().to_string()
                        };
                        (self.on_submit)(text);
                        if !self.dismiss_after_child_accept {
                            self.completion = Some(ViewCompletion::Accepted);
                        }
                    }
                } else {
                    self.textarea.input(key_event);
                }
            }
            KeyEvent {
                code: KeyCode::Char(_),
                modifiers,
                ..
            } if !has_ctrl_or_alt(modifiers) && self.textarea.allows_paste_burst() => {
                let paste_like_burst = self.paste_burst.on_plain_char_no_hold(now).is_some();
                self.textarea.input(key_event);
                if paste_like_burst {
                    self.paste_burst.extend_window(now);
                }
            }
            KeyEvent {
                code: KeyCode::Tab,
                modifiers,
                ..
            } if !has_ctrl_or_alt(modifiers) && self.textarea.allows_paste_burst() => {
                let in_paste_burst = self.paste_burst.direct_insert_newline_should_insert(now);
                self.textarea.input(key_event);
                if in_paste_burst {
                    self.paste_burst.extend_window(now);
                }
            }
            other => {
                self.textarea.input(other);
                self.paste_burst.clear_after_explicit_paste();
            }
        }
    }
}

impl BottomPaneView for CustomPromptView {
    fn cancel_vim_count(&mut self) {
        self.textarea.cancel_vim_count();
    }

    fn keymap_contexts(&self) -> KeymapContextSet {
        KeymapContextSet::new(self.textarea.keymap_context())
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        self.handle_key_event_at(key_event, Instant::now());
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.completion = Some(ViewCompletion::Cancelled);
        CancellationEvent::Handled
    }

    fn selectable_area(&self) -> Option<Rect> {
        let area = self.back_button.as_ref()?.area.get();
        (!area.is_empty()).then_some(area)
    }

    fn handle_rendered_mouse(&mut self, mouse: MouseEvent) {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && self
                .selectable_area()
                .is_some_and(|area| area.contains((mouse.column, mouse.row).into()))
        {
            self.on_ctrl_c();
        }
    }

    fn prefer_esc_to_handle_key_event(&self) -> bool {
        self.textarea
            .should_handle_vim_insert_escape(KeyEvent::from(KeyCode::Esc))
    }

    fn is_complete(&self) -> bool {
        self.completion.is_some()
    }

    fn completion(&self) -> Option<ViewCompletion> {
        self.completion
    }

    fn dismiss_after_child_accept(&self) -> bool {
        self.dismiss_after_child_accept
    }

    fn handle_paste(&mut self, pasted: String) -> bool {
        if pasted.is_empty() {
            return false;
        }
        self.textarea.insert_str(&pasted);
        self.paste_burst.clear_after_explicit_paste();
        true
    }
}

#[cfg(test)]
#[path = "custom_prompt_view_tests.rs"]
mod tests;

impl Renderable for CustomPromptView {
    fn desired_height(&self, width: u16) -> u16 {
        self.picker_desired_height(width)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        if !area.is_empty() {
            self.render_picker(area, buf);
        } else if let Some(button) = &self.back_button {
            button.area.set(Rect::default());
        }
    }

    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        if self
            .back_button
            .as_ref()
            .is_some_and(|button| button.focused)
        {
            return None;
        }
        self.picker_cursor_pos(area)
    }

    fn cursor_style(&self, _area: Rect) -> crossterm::cursor::SetCursorStyle {
        if self.textarea.uses_vim_insert_cursor() {
            crossterm::cursor::SetCursorStyle::SteadyBar
        } else {
            crossterm::cursor::SetCursorStyle::DefaultUserShape
        }
    }
}
