//! [ag] Keep the selected attachment and its enlarged view with the active chat.
use super::App;
use crate::app_server_session::AppServerSession;
use crate::custom_terminal::Frame;
use crate::pets::ImageProtocol;
use crate::transcript_image::ImagePlacement;
use crate::transcript_image::TranscriptImage;
use crate::transcript_image::attachments::Action;
use crate::transcript_image::attachments::Attachment;
use crate::transcript_image::attachments::Hit;
use crate::transcript_image::attachments::render_attachment;
use crate::transcript_image::background::ImageLoader;
use crate::tui::FrameRequester;
use crate::tui::Tui;
use crate::tui::TuiEvent;
use crossterm::event::KeyCode;
use crossterm::event::KeyEventKind;
use crossterm::event::MouseButton;
use crossterm::event::MouseEventKind;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
use std::sync::Arc;

mod external;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Viewer {
    selection: Option<Hit>,
    fullscreen: Option<Fullscreen>,
    pressed: Option<Hit>,
}

#[derive(Default)]
struct Fullscreen {
    loading: ImageLoader<(Rect, Option<Arc<TranscriptImage>>)>,
    ready: Option<(Rect, Option<Arc<TranscriptImage>>)>,
}

impl App {
    pub(super) fn configure_attachment_previews(&mut self) {
        let chat = &mut self.chat_widget;
        let rows = chat.local_settings.tui.image_preview_size.rows();
        let viewer = &mut chat.fork.previews;
        let selected = viewer.selection.as_ref();
        let sent = selected.and_then(|hit| Some((hit.owner?, hit.attachment.clone())));
        if let Some(images) = &mut chat.composer_images {
            images.draft.preferred = rows;
            images.draft.expanded = selected
                .filter(|hit| hit.owner.is_none())
                .map(|hit| hit.attachment.clone());
        } else if selected.is_some_and(|hit| hit.owner.is_none()) {
            *viewer = Viewer::default();
        }
        self.transcript_view.configure_previews(rows, sent);
    }

    fn attachment_hit(&self, x: u16, y: u16) -> Option<Hit> {
        if let Some(images) = &self.chat_widget.composer_images
            && let Some(hit) = images
                .draft
                .hits
                .borrow()
                .iter()
                .find(|hit| hit.area.contains((x, y).into()))
        {
            return Some(hit.clone());
        }
        self.transcript_view
            .preview_hits()
            .into_iter()
            .find(|hit| hit.area.contains((x, y).into()))
    }

    pub(super) fn handle_preview_input(
        &mut self,
        tui: &Tui,
        server: &AppServerSession,
        event: &TuiEvent,
    ) -> bool {
        self.preview_input(tui, event, |app, source| {
            external::open(app, tui, server, source)
        })
    }

    fn preview_input(
        &mut self,
        tui: &Tui,
        event: &TuiEvent,
        open: impl FnOnce(&mut App, Attachment),
    ) -> bool {
        if !tui.is_owned_screen()
            || self.overlay.is_some()
            || !self.chat_widget.no_modal_or_popup_active()
            || self.agents_overview_present()
        {
            return false;
        }
        let viewer = &mut self.chat_widget.fork.previews;
        let escape = matches!(event, TuiEvent::Key(key) if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc);
        if viewer.fullscreen.is_some() {
            if escape
                || matches!(event, TuiEvent::Mouse(mouse) if mouse.kind == MouseEventKind::Up(MouseButton::Left))
            {
                viewer.fullscreen = None;
                tui.frame_requester().schedule_frame();
            }
            return matches!(
                event,
                TuiEvent::Key(_) | TuiEvent::Mouse(_) | TuiEvent::Paste(_)
            );
        }
        if escape && viewer.selection.take().is_some() {
            tui.frame_requester().schedule_frame();
            return true;
        }
        let TuiEvent::Mouse(mouse) = event else {
            return false;
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if mouse.modifiers.is_empty() => {
                let hit = self.attachment_hit(mouse.column, mouse.row);
                let consumed = hit.is_some();
                self.chat_widget.fork.previews.pressed = hit;
                consumed
            }
            MouseEventKind::Drag(MouseButton::Left) => viewer.pressed.is_some(),
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(press) = viewer.pressed.take() else {
                    return false;
                };
                if let Some(hit) = self.attachment_hit(mouse.column, mouse.row)
                    && press.attachment == hit.attachment
                    && press.owner == hit.owner
                    && press.action == hit.action
                {
                    match hit.action {
                        Action::Toggle => {
                            let viewer = &mut self.chat_widget.fork.previews;
                            let selected = viewer.selection.as_ref().is_some_and(|old| {
                                old.owner == hit.owner && old.attachment == hit.attachment
                            });
                            viewer.selection = (!selected).then_some(hit);
                        }
                        Action::Fullscreen => {
                            self.chat_widget.fork.previews.fullscreen = Some(Fullscreen::default())
                        }
                        Action::External => open(self, hit.attachment),
                    }
                    tui.frame_requester().schedule_frame();
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn paint_fullscreen_attachment(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
    ) {
        if self.overlay.is_some() || !self.chat_widget.no_modal_or_popup_active() {
            return;
        }
        let Some(protocol) = self.transcript_view.image_protocol else {
            return;
        };
        let cell_size = self.transcript_view.cell_size;
        let viewer = &mut self.chat_widget.fork.previews;
        if let (Some(hit), Some(view)) = (&viewer.selection, &mut viewer.fullscreen) {
            view.paint(frame, frames, &hit.attachment, protocol, cell_size);
        }
    }
}

impl Fullscreen {
    fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        source: &Attachment,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
    ) {
        let viewport = frame.area();
        let mut area = Rect {
            height: viewport.height.saturating_sub(1),
            ..viewport
        };
        if let (ImageProtocol::Sixel, Some((w, h))) = (protocol, cell_size) {
            let edge = crate::image_decode::MAX_PREVIEW_EDGE;
            area.width = area.width.min((edge / w.max(1)) as u16);
            area.height = area.height.min((edge / h.max(1)) as u16);
            area.x += (viewport.width - area.width) / 2;
            area.y += (viewport.height - area.height) / 2;
        }
        if viewport.is_empty() {
            return;
        }
        frame.image_placements.clear();
        frame.cursor_position = None;
        Clear.render(viewport, frame.buffer);
        if let Some(result) = self.loading.poll() {
            self.ready = Some(result);
        }
        let mut hint = "Loading image   Esc to return";
        if let Some((size, image)) = &self.ready
            && *size == area
        {
            if let Some(image) = image {
                frame.image_placements.push(ImagePlacement {
                    image: Arc::clone(image),
                    area,
                    first_row: 0,
                    file: None,
                    terminal_id: None,
                });
                hint = "Click or press Esc to return";
            } else {
                hint = "Cannot load image   Esc to return";
            }
        } else if !area.is_empty() && !self.loading.is_loading() {
            let source = source.clone();
            self.loading.start(frames, async { true }, move || {
                let image = source
                    .preview()
                    .and_then(|preview| render_attachment(&preview, protocol, cell_size, area));
                (area, image)
            });
        }
        frame.buffer.set_stringn(
            viewport.x,
            viewport.bottom() - 1,
            hint,
            usize::from(viewport.width),
            crate::style::secondary_text_style(),
        );
    }
}
