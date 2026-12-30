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
use crossterm::event::KeyCode;
use crossterm::event::KeyEventKind;
use crossterm::event::MouseButton;
use crossterm::event::MouseEventKind;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
#[cfg(test)]
use std::sync::Arc;

mod external;
mod lightbox;
use lightbox::Lightbox;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Viewer {
    overlay: Overlay,
    selection: Option<Hit>,
    fullscreen: Option<Fullscreen>,
    pressed: Option<Hit>,
}

impl Viewer {
    pub(super) fn selected_image(&self) -> Option<(Owner, Attachment)> {
        let hit = self.selection.as_ref()?;
        Some((hit.owner?, hit.attachment.clone()))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct FullscreenSize {
    area: Rect,
    protocol: ImageProtocol,
    cell_size: Option<(u32, u32)>,
}

type FullscreenFrame = (FullscreenSize, Option<ImagePlacement>);

struct Fullscreen {
    source: Attachment,
    lightbox: Option<Lightbox>,
    pressed: Option<Action>,
    loading: ImageLoader<FullscreenFrame>,
    ready: Option<FullscreenFrame>,
}

impl App {
    pub(super) fn configure_attachment_previews(&mut self, interactive: bool) {
        let chat = &mut self.chat_widget;
        let rows = chat.local_settings.tui.image_preview_size.rows();
        let viewer = &mut chat.fork.previews;
        let selected = viewer.selection.as_ref();
        let sent = viewer.selected_image();
        if let Some(images) = &mut chat.composer_images {
            images.draft.preferred = rows;
            images.draft.interactive = interactive;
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

    fn remove_preview(&mut self, source: &Attachment, mouse: crossterm::event::MouseEvent) {
        if let Attachment::Draft(image) = source
            && self.chat_widget.remove_draft_image(image, mouse)
        {
            let viewer = &mut self.chat_widget.fork.previews;
            viewer.fullscreen = None;
            if viewer
                .selection
                .as_ref()
                .is_some_and(|hit| hit.attachment == *source)
            {
                viewer.selection = None;
            }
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
        let viewer = &mut self.chat_widget.fork.previews;
        let escape = matches!(event, TuiEvent::Key(key) if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc);
        if let Some(view) = &mut viewer.fullscreen {
            let arrow = match event {
                TuiEvent::Key(key)
                    if key.kind == KeyEventKind::Press && key.modifiers.is_empty() =>
                {
                    Some(key.code)
                }
                _ => None,
            };
            if escape || arrow == Some(KeyCode::Left) {
                viewer.fullscreen = None;
                tui.frame_requester().schedule_frame();
            } else if arrow == Some(KeyCode::Right) {
                view.pressed = None;
                let source = view.source.clone().viewer_source();
                open(self, source);
            } else if let TuiEvent::Mouse(mouse) = event {
                let action = view.action_at(mouse.column, mouse.row);
                match mouse.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        view.pressed = mouse.modifiers.is_empty().then_some(action);
                    }
                    MouseEventKind::Up(MouseButton::Left) => {
                        if view.pressed.take() == Some(action) {
                            let source = view.source.clone();
                            match action {
                                Action::Remove => self.remove_preview(&source, *mouse),
                                Action::External => open(self, source.viewer_source()),
                                Action::Toggle | Action::Fullscreen => viewer.fullscreen = None,
                            }
                        }
                        tui.frame_requester().schedule_frame();
                    }
                    _ => {}
                }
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
                            self.chat_widget.fork.previews.fullscreen = Some(Fullscreen {
                                source: hit.attachment,
                                lightbox: None,
                                pressed: None,
                                loading: ImageLoader::default(),
                                ready: None,
                            })
                        }
                        Action::External => open(self, hit.attachment.viewer_source()),
                        Action::Remove => self.remove_preview(&hit.attachment, *mouse),
                    }
                    tui.frame_requester().schedule_frame();
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn hovered_preview(&self, point: Option<Position>) -> Option<Rect> {
        let point = point?;
        if let Some(view) = &self.chat_widget.fork.previews.fullscreen {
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
        if let Some(view) = &mut viewer.fullscreen {
            view.paint(frame, frames, protocol, cell_size);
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

impl Fullscreen {
    fn action_at(&self, x: u16, y: u16) -> Action {
        self.lightbox
            .and_then(|layout| {
                layout
                    .buttons()
                    .find(|(rect, _, _)| rect.contains((x, y).into()))
            })
            .map_or(Action::Toggle, |(_, _, action)| action)
    }

    fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
    ) {
        let viewport = frame.area();
        self.lightbox = None;
        let layout = Lightbox::new(viewport, matches!(self.source, Attachment::Draft(_)));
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
                self.lightbox = Some(layout);
                return;
            } else {
                hint = "Cannot load image   Esc to return";
            }
        } else if !self.loading.is_loading() {
            let source = self.source.clone();
            self.loading.start(frames, async { true }, move || {
                let image = source.preview().and_then(|preview| {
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
