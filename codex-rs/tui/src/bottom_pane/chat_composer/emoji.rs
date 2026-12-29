//! [ag] Complete a colon-prefixed emoji name at the draft cursor.
use super::ActivePopup;
use super::ChatComposer;
use super::DismissedToken;
use super::InputResult;
use crate::bottom_pane::scroll_state::ScrollState;
use crate::bottom_pane::textarea::TextArea;
use crate::dot::reactions::CHOICES;
use crate::keymap::ListAction;
use crate::style::selection_style;
use crate::style::shortcut_hud_style;
use codex_utils_fuzzy_match::fuzzy_match;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use emojis::Emoji;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Widget;
use std::ops::Range;

const MAX_ROWS: u16 = 6;
const MAX_WIDTH: u16 = 32;

pub(super) struct EmojiPopup {
    range: Range<usize>,
    query: String,
    matches: Vec<&'static Emoji>,
    state: ScrollState,
}

fn token(textarea: &TextArea) -> Option<(Range<usize>, &str)> {
    let end = textarea.cursor();
    let word = textarea.text()[..end].rsplit(char::is_whitespace).next()?;
    let query = word.strip_prefix(':')?;
    let range = end - word.len()..end;
    if textarea.is_vim_normal_mode()
        || !query
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'+' | b'-'))
        || textarea
            .text_element_ranges_overlapping(range.clone())
            .next()
            .is_some()
    {
        return None;
    }
    Some((range, query))
}

fn search(query: &str) -> Vec<&'static Emoji> {
    if query.is_empty() {
        return CHOICES
            .iter()
            .filter_map(|(glyph, ..)| emojis::get(glyph))
            .collect();
    }
    let mut matches = Vec::new();
    for emoji in emojis::iter() {
        let variants = emoji.skin_tones().into_iter().flatten().skip(1);
        for entry in std::iter::once(emoji).chain(variants) {
            let common = CHOICES.iter().find(|(glyph, ..)| *glyph == entry.as_str());
            let aliases = common.into_iter().flat_map(|(_, label, aliases)| {
                std::iter::once(*label).chain(aliases.split_whitespace())
            });
            let terms = entry
                .shortcodes()
                .chain(std::iter::once(entry.name()))
                .chain(aliases);
            let best = terms
                .filter(|term| term.len() >= query.len())
                .filter_map(|term| {
                    fuzzy_match(term, query)
                        .map(|(_, score)| (!term.eq_ignore_ascii_case(query), score))
                })
                .min();
            if let Some(score) = best {
                matches.push((score, common.is_none(), entry));
            }
        }
    }
    matches.sort_by_key(|&(score, uncommon, _)| (score, uncommon));
    matches.into_iter().map(|(_, _, entry)| entry).collect()
}

impl ChatComposer {
    pub(super) fn sync_emoji_popup(&mut self) {
        let Some((range, query)) = token(&self.draft.textarea) else {
            self.popups.dismissed_emoji_token = None;
            self.popups.active = ActivePopup::None;
            return;
        };
        if self
            .popups
            .dismissed_emoji_token
            .as_ref()
            .is_some_and(|dismissed| dismissed.matches(&self.draft.textarea, &range, query))
        {
            self.popups.active = ActivePopup::None;
            return;
        }
        self.popups.dismissed_emoji_token = None;
        if matches!(&self.popups.active, ActivePopup::Emoji(popup) if popup.range == range && popup.query == query)
        {
            return;
        }
        let matches = search(query);
        let mut state = ScrollState::new();
        state.clamp_selection(matches.len());
        self.popups.active = if matches.is_empty() {
            ActivePopup::None
        } else {
            ActivePopup::Emoji(EmojiPopup {
                range,
                query: query.to_owned(),
                matches,
                state,
            })
        };
    }

    pub(super) fn dismiss_emoji_popup(&mut self) {
        if let ActivePopup::Emoji(popup) = &self.popups.active {
            self.popups.dismissed_emoji_token = Some(DismissedToken::new(
                &self.draft.textarea,
                popup.range.clone(),
                popup.query.clone(),
            ));
            self.popups.active = ActivePopup::None;
        }
    }

    pub(super) fn handle_emoji_key(&mut self, key: KeyEvent) -> (InputResult, bool) {
        if self.draft.paste_burst.is_active() {
            return self.handle_input_basic(key);
        }
        let ActivePopup::Emoji(popup) = &mut self.popups.active else {
            unreachable!()
        };
        match (key.code, key.modifiers) {
            (KeyCode::Up, KeyModifiers::NONE) | (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
                popup.state.apply_vertical_action(
                    ListAction::MoveUp,
                    popup.matches.len(),
                    usize::from(MAX_ROWS),
                );
            }
            (KeyCode::Down, KeyModifiers::NONE) | (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
                popup.state.apply_vertical_action(
                    ListAction::MoveDown,
                    popup.matches.len(),
                    usize::from(MAX_ROWS),
                );
            }
            (KeyCode::Esc, KeyModifiers::NONE) => self.dismiss_emoji_popup(),
            (KeyCode::Enter | KeyCode::Tab, KeyModifiers::NONE) => {
                if let Some(index) = popup.state.selected_idx {
                    let glyph = popup.matches[index].as_str();
                    self.draft
                        .textarea
                        .replace_range(popup.range.clone(), glyph);
                    self.draft
                        .textarea
                        .set_cursor(popup.range.start + glyph.len());
                }
                self.popups.active = ActivePopup::None;
            }
            _ => return self.handle_input_basic(key),
        }
        (InputResult::None, true)
    }

    pub(super) fn emoji_popup_rect(&self, area: Rect, textarea: Rect) -> Rect {
        let ActivePopup::Emoji(popup) = &self.popups.active else {
            return area;
        };
        let cursor = self
            .draft
            .textarea
            .cursor_pos_with_state(textarea, *self.draft.textarea_state.borrow());
        let x = cursor.map_or(textarea.x, |(x, _)| {
            x.saturating_sub(u16::try_from(popup.query.len() + 1).unwrap_or(u16::MAX))
                .max(textarea.x)
        });
        let width = area.width.min(MAX_WIDTH);
        Rect {
            x: x.clamp(area.left(), area.right() - width),
            width,
            ..area
        }
    }
}

impl EmojiPopup {
    pub(super) fn height(&self) -> u16 {
        self.matches.len().min(usize::from(MAX_ROWS)) as u16
    }

    pub(super) fn render(&self, area: Rect, buf: &mut Buffer) {
        let mut state = self.state;
        state.ensure_visible(self.matches.len(), usize::from(area.height));
        for (row, (index, entry)) in area
            .rows()
            .zip(self.matches.iter().enumerate().skip(state.scroll_top))
        {
            let style = if state.selected_idx == Some(index) {
                selection_style()
            } else {
                shortcut_hud_style()
            };
            let name = entry
                .shortcodes()
                .find(|name| name.chars().next().is_some_and(char::is_alphabetic))
                .map_or_else(|| entry.name().to_owned(), |name| format!(":{name}:"));
            Line::from(format!(" {}  {name}", entry.as_str()))
                .style(style)
                .render(row, buf);
        }
    }
}

#[cfg(test)]
#[path = "emoji_tests.rs"]
mod tests;
