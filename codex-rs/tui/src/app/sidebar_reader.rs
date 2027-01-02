//! Both sidebar readers borrow their transcript from the caller that authorized it.
use super::side_pane;
use super::sidebar_document;
use crate::custom_terminal::Frame;
use crate::footer_hint::HintFocus;
use crate::key_hint::KeyBindingListExt;
use crate::keymap::ListAction;
use crate::keymap::RuntimeKeymap;
use crate::motion::MotionMode;
use crate::thread_transcript::TranscriptCells;
use crate::transcript_view::TranscriptView;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Clear;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;
use std::time::Duration;
use std::time::Instant;

pub(super) struct SidebarReader<'a> {
    pub view: &'a mut TranscriptView,
    pub cells: &'a TranscriptCells,
}

pub(super) struct Layout {
    pub area: Rect,
    pub width: u16,
    pub motion: MotionMode,
    pub hint_focus: HintFocus,
    pub resizing: bool,
    pub now: Instant,
    pub model: Line<'static>,
}

pub(super) struct PaintedReader {
    pub bottom_area: Rect,
    pub feedback_tick: Option<Duration>,
    pub button: Rect,
}

pub(super) enum Action {
    Navigate,
    Close,
    Unhandled,
}

impl SidebarReader<'_> {
    pub(super) fn key(&mut self, key: KeyEvent, keymap: &RuntimeKeymap) -> Action {
        if key.kind == KeyEventKind::Release || self.view.has_active_interaction() {
            return Action::Unhandled;
        }
        if keymap.app.find_transcript.is_pressed(key) || keymap.pager.find.is_pressed(key) {
            self.view.begin_search();
            return Action::Navigate;
        }
        if keymap.app.select_transcript.is_pressed(key) {
            self.view.begin_select_mode(self.cells);
            return Action::Navigate;
        }
        if self.view.navigate_pager(key, self.cells, &keymap.pager) {
            return Action::Navigate;
        }
        if key.kind == KeyEventKind::Press
            && keymap.list.action_for(key) == Some(ListAction::Cancel)
        {
            return Action::Close;
        }
        Action::Unhandled
    }

    pub(super) fn paint(
        self,
        frame: &mut Frame<'_>,
        layout: Layout,
        keymap: &RuntimeKeymap,
        close: bool,
        action: Option<Line<'_>>,
    ) -> PaintedReader {
        let Self { view, cells } = self;
        let Layout {
            area,
            width,
            motion,
            hint_focus,
            resizing,
            now,
            mut model,
        } = layout;
        let back = keymap
            .list
            .primary_hint(ListAction::Cancel)
            .filter(|_| hint_focus.is_active() && !view.has_active_interaction());
        let heading = back.map_or_else(
            || "Watch only".to_owned(),
            |hint| {
                let action = if close { "close" } else { "back to agents" };
                format!("{} {action} · Watch only", hint.display_label())
            },
        );
        let heading = Line::from(heading).dim();
        view.set_keymap_bindings(keymap);
        Clear.render(area, frame.buffer);
        let row = Rect {
            height: area.height.min(1),
            ..area
        };
        let action_width = action
            .as_ref()
            .map_or(0, |line| line.width().min(usize::from(row.width)) as u16);
        let button = Rect {
            x: row.right() - action_width,
            width: action_width,
            ..row
        };
        heading.render(
            Rect {
                width: row.width - action_width,
                ..row
            },
            frame.buffer,
        );
        if let Some(action) = action {
            action.render(button, frame.buffer);
        }
        let mut body = Rect {
            y: area.y.saturating_add(1),
            height: area.height.saturating_sub(1),
            ..area
        };
        let footer = hint_focus
            .is_active()
            .then(|| view.footer_with_navigation(body.width, motion, "end latest"))
            .flatten();
        let text = if resizing {
            crate::sidebar_chooser::resize_hint(side_pane::RESIZE_HINT, body.width).into()
        } else if let Some(footer) = &footer {
            footer.text.clone()
        } else if !hint_focus.is_active()
            && let Some((query, _)) = view.search_footer(body.width)
        {
            query.into()
        } else {
            let hints = sidebar_document::footer::reading_hints::<()>(
                keymap,
                sidebar_document::footer::PagerHints::SingleKeys,
                None,
            );
            let width = if model.width() == 0 {
                body.width
            } else {
                body.width
                    .saturating_sub(model.width() as u16)
                    .saturating_sub(2)
            };
            let hints = hint_focus.render_row(hints, width).line;
            if model.width() == 0 {
                hints.into()
            } else {
                if hints.width() > 0 {
                    model.push_span("  ");
                    model.spans.extend(hints.spans);
                }
                model.into()
            }
        };
        let footer_height = body.height.saturating_sub(1).min(text.height() as u16);
        body.height -= footer_height;
        let gap = if body.height > 1 {
            body.height -= 1;
            Some(Rect {
                y: body.bottom(),
                height: 1,
                ..body
            })
        } else {
            None
        };
        let bottom_area = Rect {
            y: area.bottom() - footer_height,
            height: footer_height,
            ..area
        };
        body.width = width;
        view.render_with_turn_tip_space(body, frame.buffer, cells, /*tip*/ None);
        view.finish_collapse_layout(cells);
        // Escape leaves the reader instead of following the latest reply.
        let show_follow_control = std::mem::replace(&mut view.show_follow_control, false);
        let feedback_tick = view.render_composer_gap(gap, /*hint*/ None, frame.buffer, now);
        view.show_follow_control = show_follow_control;
        Paragraph::new(text).render(bottom_area, frame.buffer);
        if footer_height > 0
            && let Some(column) = footer.and_then(|footer| footer.cursor_column)
        {
            frame.set_cursor_position((bottom_area.x + column, bottom_area.y));
        }
        PaintedReader {
            bottom_area,
            feedback_tick,
            button,
        }
    }
}
