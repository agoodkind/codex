//! [ag] A picker operation owns input until its caller replaces or dismisses this view.
use super::BottomPaneView;
use super::CancellationEvent;
use super::menu_surface_padding_height;
use super::picker_style::ForkPickerStyles;
use super::render_menu_surface;
use super::selection_popup_common::menu_surface_inset;
use crate::motion::MotionMode;
use crate::motion::loading_glyph;
use crate::render::renderable::Renderable;
use crate::style::user_message_style;
use crate::tui::FrameRequester;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;
use std::time::Instant;

pub(crate) struct ProgressView {
    pub id: &'static str,
    pub title: String,
    pub detail: String,
    pub started: Instant,
    pub motion: MotionMode,
    pub frames: FrameRequester,
}

impl ProgressView {
    fn content(&self, glyph: &'static str) -> Paragraph<'_> {
        let styles = ForkPickerStyles::new(user_message_style().bg, /*focus*/ None);
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(glyph, styles.value),
                "  ".into(),
                self.title.as_str().bold(),
            ]),
            Line::from(Span::styled(self.detail.as_str(), styles.secondary)),
        ])
        .wrap(Wrap { trim: false })
    }
}

impl Renderable for ProgressView {
    fn desired_height(&self, width: u16) -> u16 {
        let inner = menu_surface_inset(Rect::new(0, 0, width, u16::MAX));
        self.content(" ").desired_height(inner.width.max(1)) + menu_surface_padding_height()
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let inner = render_menu_surface(area, buf);
        let glyph = loading_glyph(self.started, self.motion, &self.frames);
        self.content(glyph).render(inner, buf);
    }
}

impl BottomPaneView for ProgressView {
    fn view_id(&self) -> Option<&'static str> {
        Some(self.id)
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        CancellationEvent::Handled
    }

    fn prefer_esc_to_handle_key_event(&self) -> bool {
        true
    }
}
