//! [ag] Keep the selected attachment and its enlarged view with the active chat.
use super::App;
use crate::app_server_session::AppServerSession;
use crate::custom_terminal::Frame;
use crate::pets::ImageProtocol;
use crate::transcript_image::ImagePlacement;
use crate::transcript_image::attachments::Action;
use crate::transcript_image::attachments::Attachment;
use crate::transcript_image::attachments::Corners;
use crate::transcript_image::attachments::Hit;
use crate::transcript_image::attachments::Overlay;
use crate::transcript_image::attachments::Owner;
use crate::transcript_image::attachments::Surface;
use crate::transcript_image::attachments::TRASH;
use crate::transcript_image::background::ImageLoader;
use crate::tui::FrameRequester;
use crate::tui::Tui;
use crate::tui::TuiEvent;
use codex_image_preview::Effect;
use codex_image_preview::Event;
use codex_image_preview::Fullscreen;
use codex_image_preview::Lightbox;
use crossterm::event::MouseButton;
use crossterm::event::MouseEventKind;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
#[cfg(test)]
use std::sync::Arc;

mod external;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Viewer {
    overlay: Overlay,
    state: codex_image_preview::Viewer,
    image: FullscreenImage,
}

impl Viewer {
    pub(super) fn selected_image(&self) -> Option<(Owner, Attachment)> {
        self.state.selected_image()
    }
}

#[derive(Clone, Copy, PartialEq)]
struct FullscreenSize {
    area: Rect,
    protocol: ImageProtocol,
    cell_size: Option<(u32, u32)>,
}

type FullscreenFrame = (FullscreenSize, Option<ImagePlacement>);

#[derive(Default)]
struct FullscreenImage {
    loading: ImageLoader<FullscreenFrame>,
    ready: Option<FullscreenFrame>,
}

impl App {
    pub(super) fn configure_attachment_previews(&mut self, interactive: bool) {
        let chat = &mut self.chat_widget;
        let rows = chat.local_settings.tui.image_preview_size.rows();
        let viewer = &mut chat.fork.previews;
        let selected = viewer.state.selected_draft();
        let sent = viewer.selected_image();
        if let Some(images) = &mut chat.composer_images {
            images.draft.preferred = rows;
            images.draft.interactive = interactive;
            images.draft.expanded = selected.cloned();
        } else if selected.is_some() {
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

    fn remove_preview(&mut self, source: &Attachment, mouse: crossterm::event::MouseEvent) {
        if let Attachment::Draft(image) = source
            && self.chat_widget.remove_draft_image(image, mouse)
        {
            let viewer = &mut self.chat_widget.fork.previews;
            viewer.state.removed(source);
            viewer.image = FullscreenImage::default();
            if let Some(images) = &self.chat_widget.composer_images {
                images.draft.hits.borrow_mut().clear();
            }
        }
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
        let fullscreen = self.chat_widget.fork.previews.state.fullscreen.is_some();
        let (input, hit) = match event {
            TuiEvent::Mouse(mouse) => {
                let hit = if !fullscreen
                    && matches!(
                        mouse.kind,
                        MouseEventKind::Down(MouseButton::Left)
                            | MouseEventKind::Up(MouseButton::Left)
                    ) {
                    self.attachment_hit(mouse.column, mouse.row)
                } else {
                    None
                };
                (Event::Mouse(*mouse), hit)
            }
            TuiEvent::Key(key) => (Event::Key(*key), None),
            TuiEvent::Paste(_) => (Event::Paste, None),
            _ => return false,
        };
        let viewer = &mut self.chat_widget.fork.previews;
        let effect = viewer.state.input(input, hit);
        if fullscreen != viewer.state.fullscreen.is_some() {
            viewer.image = FullscreenImage::default();
        }
        match effect {
            Effect::Ignored => return false,
            Effect::Consumed => return true,
            Effect::Open(source) => {
                open(self, source);
                if matches!(event, TuiEvent::Key(_)) {
                    return true;
                }
            }
            Effect::Remove(source, mouse) => self.remove_preview(&source, mouse),
            Effect::Redraw => {}
        }
        tui.frame_requester().schedule_frame();
        true
    }

    pub(super) fn hovered_preview(&self, point: Option<Position>) -> Option<Rect> {
        let point = point?;
        if let Some(view) = &self.chat_widget.fork.previews.state.fullscreen {
            return view
                .lightbox
                .map(|layout| layout.viewport)
                .filter(|area| area.contains(point));
        }
        if let Some(images) = &self.chat_widget.composer_images
            && let Some(hit) = images
                .draft
                .hits
                .borrow()
                .iter()
                .find(|hit| hit.hover.contains(point))
        {
            return Some(hit.hover);
        }
        self.transcript_view
            .preview_hits()
            .into_iter()
            .find(|hit| hit.hover.contains(point))
            .map(|hit| hit.hover)
    }

    pub(super) fn paint_attachment_controls(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        mouse: Option<crossterm::event::MouseEvent>,
    ) {
        if self.overlay.is_some() || !self.chat_widget.no_modal_or_popup_active() {
            return;
        }
        let Some(protocol) = self.transcript_view.image_protocol else {
            return;
        };
        let cell_size = self.transcript_view.cell_size;
        let point = mouse.map(|mouse| Position::new(mouse.column, mouse.row));
        let viewer = &mut self.chat_widget.fork.previews;
        if let Some(view) = &mut viewer.state.fullscreen {
            viewer.image.paint(view, frame, frames, protocol, cell_size);
        } else if let Some(point) = point
            && let Some(hit) = self.attachment_hit(point.x, point.y)
        {
            if let Some(index) = frame
                .image_placements
                .iter()
                .position(|placement| placement.area == hit.hover)
            {
                let corners = if hit.owner.is_none() {
                    Corners::Draft
                } else {
                    Corners::Preview
                };
                self.chat_widget
                    .fork
                    .previews
                    .overlay
                    .show(frame, index, corners);
            } else if hit.action == Action::Remove {
                // A failed draft attachment has a text label and no image.
                frame.buffer.set_string(
                    hit.area.x,
                    hit.area.y,
                    TRASH,
                    crate::style::secondary_text_style(),
                );
            }
        }
    }
}

impl FullscreenImage {
    fn paint(
        &mut self,
        view: &mut Fullscreen,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
    ) {
        let viewport = frame.area();
        view.lightbox = None;
        let layout = Lightbox::new(viewport, matches!(view.source, Attachment::Draft(_)));
        let requested = FullscreenSize {
            area: viewport,
            protocol,
            cell_size,
        };
        if viewport.is_empty() {
            return;
        }
        frame.image_placements.clear();
        frame.cursor_position = None;
        Clear.render(viewport, frame.buffer);
        frame.buffer.set_style(
            layout.image,
            ratatui::style::Style::default()
                .bg(ratatui::style::Color::Rgb(0, 0, 0))
                .fg(ratatui::style::Color::White),
        );
        if let Some(result) = self.loading.poll() {
            self.ready = Some(result);
        }
        let mut hint = "Loading image   Esc to return";
        if let Some((size, loaded)) = &self.ready
            && *size == requested
        {
            if let Some(placement) = loaded {
                frame.image_placements.push(placement.registration());
                for (rect, label, _) in layout.buttons() {
                    frame.buffer.set_string(
                        rect.x,
                        rect.y,
                        label,
                        crate::style::footer_hint_label_style(),
                    );
                }
                view.lightbox = Some(layout);
                return;
            } else {
                hint = "Cannot load image   Esc to return";
            }
        } else if !self.loading.is_loading() {
            let source = view.source.clone();
            self.loading.start(frames, async { true }, move || {
                let image =
                    crate::transcript_image::attachments::preview(&source).and_then(|preview| {
                        crate::transcript_image::attachments::render_attachment(
                            &preview,
                            protocol,
                            cell_size,
                            layout.image,
                            Surface::Lightbox,
                        )
                    });
                (
                    requested,
                    image.map(|image| ImagePlacement {
                        area: image.centered_in(layout.image),
                        image,
                        first_row: 0,
                        file: None,
                        terminal_id: None,
                    }),
                )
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
