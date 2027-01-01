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
use crossterm::event::MouseEventKind;
use crossterm::event::{KeyCode, KeyEventKind, MouseButton};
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
    overlays: Vec<Overlay>,
    draft_focus: Option<Attachment>,
    state: codex_image_preview::Viewer,
    image: FullscreenImage,
}

impl Viewer {
    pub(super) fn fullscreen_active(&self) -> bool {
        self.state.fullscreen.is_some()
    }

    pub(super) fn expanded_images(&self) -> Vec<(Owner, Attachment)> {
        self.state.expanded_images().collect()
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
        let draft_sources = chat.draft_images().to_vec();
        let viewer = &mut chat.fork.previews;
        viewer.state.retain_drafts(&draft_sources);
        if viewer.draft_focus.as_ref().is_some_and(|source| {
            matches!(source, Attachment::Draft(image) if !draft_sources.contains(image.as_ref()))
        }) {
            viewer.draft_focus = None;
        }
        let sent = viewer.expanded_images();
        if let Some(images) = &mut chat.composer_images {
            images.draft.preferred = rows;
            images.draft.interactive = interactive;
            let expanded: Vec<_> = viewer.state.expanded_drafts().cloned().collect();
            images.draft.reveal_focus = images.draft.focus != viewer.draft_focus
                || (viewer.draft_focus.is_some() && images.draft.expanded != expanded);
            images.draft.expanded = expanded;
            images.draft.focus = viewer.draft_focus.clone();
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

    fn remove_preview(&mut self, source: &Attachment, mouse: Option<crossterm::event::MouseEvent>) {
        let Attachment::Draft(image) = source else {
            return;
        };
        let old = self
            .chat_widget
            .draft_images()
            .iter()
            .filter(|entry| *entry != image.as_ref())
            .cloned()
            .collect::<Vec<_>>();
        if self.chat_widget.remove_draft_image(image, mouse) {
            let new = self.chat_widget.draft_images().to_vec();
            let viewer = &mut self.chat_widget.fork.previews;
            viewer.state.removed(source, old.into_iter().zip(new));
            viewer.draft_focus = None;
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
        if !fullscreen && let Some(effect) = self.draft_preview_input(event) {
            return self.apply_preview_effect(tui, event, effect, open);
        }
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
        self.apply_preview_effect(tui, event, effect, open)
    }

    fn apply_preview_effect(
        &mut self,
        tui: &Tui,
        event: &TuiEvent,
        effect: Effect,
        open: impl FnOnce(&mut App, Attachment),
    ) -> bool {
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
            Effect::CollapseRow(area) => {
                let hits: Vec<_> = self
                    .chat_widget
                    .composer_images
                    .iter()
                    .flat_map(|images| images.draft.hits.borrow().clone())
                    .chain(self.transcript_view.preview_hits())
                    .filter(|hit| hit.action == Action::CollapseRow && hit.area == area)
                    .collect();
                for hit in hits {
                    self.chat_widget.fork.previews.state.collapse(&hit);
                }
            }
            Effect::Redraw => {}
        }
        tui.frame_requester().schedule_frame();
        true
    }

    fn draft_preview_input(&mut self, event: &TuiEvent) -> Option<Effect> {
        let chat = &mut self.chat_widget;
        let can_focus = chat.can_focus_draft_images();
        let viewer = &mut chat.fork.previews;
        let draft = &chat.composer_images.as_ref()?.draft;
        if let TuiEvent::Mouse(mouse) = event {
            match mouse.kind {
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                    if draft
                        .viewport
                        .get()
                        .contains((mouse.column, mouse.row).into())
                        && draft.content_height.get() > draft.viewport.get().height =>
                {
                    let old = draft.scroll.get();
                    draft.scroll_to(if mouse.kind == MouseEventKind::ScrollUp {
                        old.saturating_sub(3)
                    } else {
                        old.saturating_add(3)
                    });
                    return Some(Effect::Redraw);
                }
                MouseEventKind::Down(MouseButton::Left) => viewer.draft_focus = None,
                _ => {}
            }
            return None;
        }
        if matches!(event, TuiEvent::Paste(_)) {
            viewer.draft_focus = None;
            return None;
        }
        let TuiEvent::Key(key) = event else {
            return None;
        };
        if !key.modifiers.is_empty() || key.kind == KeyEventKind::Release {
            return None;
        }
        let tiles = draft.tiles.borrow();
        let position = tiles
            .iter()
            .position(|hit| viewer.draft_focus.as_ref() == Some(&hit.attachment));
        let Some(index) = position else {
            viewer.draft_focus = None;
            if key.code == KeyCode::Up
                && can_focus
                && let Some(last) = tiles.last()
            {
                viewer.draft_focus = Some(last.attachment.clone());
                return Some(Effect::Redraw);
            }
            return None;
        };
        let hit = &tiles[index];
        let nearest_on_row = |up: bool| {
            let row = if up {
                tiles[..index]
                    .iter()
                    .rev()
                    .find(|tile| tile.area.y < hit.area.y)
            } else {
                tiles[index + 1..]
                    .iter()
                    .find(|tile| tile.area.y > hit.area.y)
            }?
            .area
            .y;
            tiles
                .iter()
                .filter(|tile| tile.area.y == row)
                .min_by_key(|tile| tile.area.x.abs_diff(hit.area.x))
        };
        let action = match key.code {
            KeyCode::Left => {
                viewer.draft_focus = Some(tiles[index.saturating_sub(1)].attachment.clone());
                return Some(Effect::Redraw);
            }
            KeyCode::Right => {
                viewer.draft_focus =
                    Some(tiles[(index + 1).min(tiles.len() - 1)].attachment.clone());
                return Some(Effect::Redraw);
            }
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                if let Some(next) = nearest_on_row(up) {
                    viewer.draft_focus = Some(next.attachment.clone());
                } else if !up {
                    viewer.draft_focus = None;
                }
                return Some(Effect::Redraw);
            }
            KeyCode::Esc => {
                if !viewer.state.collapse(hit) {
                    viewer.draft_focus = None;
                }
                return Some(Effect::Redraw);
            }
            KeyCode::Enter if viewer.state.is_expanded(hit) => Action::External,
            KeyCode::Enter | KeyCode::Char('e') => Action::Toggle,
            KeyCode::Char('f') => Action::Fullscreen,
            KeyCode::Char('o') => Action::External,
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('r') => Action::Remove,
            _ => {
                viewer.draft_focus = None;
                return None;
            }
        };
        Some(if key.kind == KeyEventKind::Press {
            viewer.state.activate(
                Hit {
                    action,
                    ..hit.clone()
                },
                None,
            )
        } else {
            Effect::Consumed
        })
    }

    pub(super) fn paint_attachment_controls(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        _mouse: Option<crossterm::event::MouseEvent>,
    ) {
        if self.overlay.is_some() || !self.chat_widget.no_modal_or_popup_active() {
            return;
        }
        let Some(protocol) = self.transcript_view.image_protocol else {
            return;
        };
        let cell_size = self.transcript_view.cell_size;
        let viewer = &mut self.chat_widget.fork.previews;
        if let Some(view) = &mut viewer.state.fullscreen {
            viewer.image.paint(view, frame, frames, protocol, cell_size);
            return;
        }
        let hits: Vec<_> = self
            .chat_widget
            .composer_images
            .iter()
            .flat_map(|images| images.draft.hits.borrow().clone())
            .chain(self.transcript_view.preview_hits())
            .collect();
        let viewer = &mut self.chat_widget.fork.previews;
        let mut previous = std::mem::take(&mut viewer.overlays);
        for index in (0..frame.image_placements.len()).rev() {
            let placement = &frame.image_placements[index];
            let Some(hit) = hits
                .iter()
                .find(|hit| hit.hover == placement.area && hit.action != Action::CollapseRow)
            else {
                continue;
            };
            let corners = if hit.owner.is_none() {
                Corners::Draft
            } else {
                Corners::Preview
            };
            let focused = viewer.draft_focus.as_ref() == Some(&hit.attachment);
            let mut overlay = previous
                .iter()
                .position(|overlay| overlay.matches(&placement.image, corners))
                .map(|index| previous.swap_remove(index))
                .unwrap_or_default();
            overlay.show_with_focus(frame, index, corners, focused);
            viewer.overlays.push(overlay);
        }
        for hit in hits.iter().filter(|hit| hit.action == Action::Remove) {
            if hit.area == Rect::new(hit.hover.x, hit.hover.y, 1, 1)
                && !frame
                    .image_placements
                    .iter()
                    .any(|placement| placement.area.intersects(hit.hover))
            {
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
        for (rect, label, _) in layout.buttons() {
            frame.buffer.set_string(
                rect.x,
                rect.y,
                label,
                crate::style::footer_hint_label_style(),
            );
        }
        view.lightbox = Some(layout);
        if let Some((size, loaded)) = &self.ready
            && *size == requested
        {
            if let Some(placement) = loaded {
                frame.image_placements.push(placement.registration());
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
            layout.image.bottom() - 1,
            hint,
            usize::from(viewport.width),
            crate::style::secondary_text_style(),
        );
    }
}
