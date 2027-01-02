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
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Viewer {
    overlay: Overlay,
    controls: Vec<Hit>,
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

    fn preview_targets(&self) -> Vec<Hit> {
        self.chat_widget
            .composer_images
            .iter()
            .filter(|_| !self.chat_widget.question_panel_visible())
            .flat_map(|images| images.draft.hits.borrow().clone())
            .chain(self.transcript_view.preview_hits())
            .collect()
    }

    pub(super) fn hovered_preview(&self, position: Option<Position>) -> Option<Rect> {
        let point = position?;
        let controls = &self.chat_widget.fork.previews.controls;
        if let (Some(first), Some(last)) = (controls.first(), controls.last())
            && first.area.y >= first.hover.bottom()
            && (first.area.union(last.area).contains(point)
                || (first.hover.left()..first.hover.right()).contains(&point.x)
                    && (first.hover.bottom()..first.area.y).contains(&point.y))
        {
            return Some(first.hover);
        }
        self.preview_targets()
            .into_iter()
            .find(|hit| hit.hover.contains(point))
            .map(|hit| hit.hover)
    }

    pub(super) fn hovered_image_button(&self, position: Option<Position>) -> Option<Rect> {
        let point = position?;
        self.chat_widget
            .fork
            .previews
            .controls
            .iter()
            .find(|hit| hit.area.contains(point))
            .map(|hit| hit.area)
    }

    fn attachment_hit(&self, x: u16, y: u16) -> Option<Hit> {
        let point = Position::new(x, y);
        let viewer = &self.chat_widget.fork.previews;
        viewer
            .controls
            .iter()
            .find(|hit| hit.area.contains(point))
            .cloned()
            .or_else(|| {
                self.preview_targets().into_iter().find(|hit| {
                    matches!(hit.action, Action::Toggle | Action::CollapseRow)
                        && hit.area.contains(point)
                })
            })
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
        let question = self.chat_widget.question_panel_visible();
        if !tui.is_owned_screen()
            || self.overlay.is_some()
            || (!question && !self.chat_widget.no_modal_or_popup_active())
            || self.agents_overview_present()
        {
            return false;
        }
        let fullscreen = self.chat_widget.fork.previews.state.fullscreen.is_some();
        if question && !fullscreen && !matches!(event, TuiEvent::Mouse(_)) {
            return false;
        }
        if !question
            && !fullscreen
            && let Some(effect) = self.draft_preview_input(event)
        {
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
                        .filter(|hit| !question || hit.owner.is_some())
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
        let was_pressed = viewer.state.pressed_control().is_some();
        let effect = viewer.state.input(input, hit);
        if was_pressed != viewer.state.pressed_control().is_some() {
            tui.frame_requester().schedule_frame();
        }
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
        use codex_image_preview::DraftNavigation;

        match codex_image_preview::draft_navigation(&tiles, position, key.code, can_focus, |hit| {
            viewer.state.is_expanded(hit)
        }) {
            DraftNavigation::Focus(next) => {
                viewer.draft_focus = next.map(|index| tiles[index].attachment.clone());
                Some(Effect::Redraw)
            }
            DraftNavigation::Collapse(index) => {
                if !viewer.state.collapse(&tiles[index]) {
                    viewer.draft_focus = None;
                }
                Some(Effect::Redraw)
            }
            DraftNavigation::Activate(index, action) => {
                if key.kind == KeyEventKind::Press {
                    Some(viewer.state.activate(
                        Hit {
                            action,
                            ..tiles[index].clone()
                        },
                        None,
                    ))
                } else {
                    Some(Effect::Consumed)
                }
            }
            DraftNavigation::Clear => {
                viewer.draft_focus = None;
                None
            }
        }
    }

    pub(super) fn paint_attachment_controls(
        &mut self,
        frame: &mut Frame<'_>,
        frames: &FrameRequester,
        mouse: Option<crossterm::event::MouseEvent>,
    ) {
        let pointer = mouse.map(|mouse| Position::new(mouse.column, mouse.row));
        let hover = self.hovered_preview(pointer).or_else(|| {
            self.chat_widget
                .fork
                .previews
                .state
                .pressed_control()
                .map(|hit| hit.hover)
        });
        self.chat_widget.fork.previews.controls.clear();
        if self.overlay.is_some()
            || (!self.chat_widget.no_modal_or_popup_active()
                && !self.chat_widget.question_panel_visible())
        {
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
        if hover.is_none() && viewer.draft_focus.is_none() {
            return;
        }
        let hits = self.preview_targets();
        let Some(area) = hover.or_else(|| {
            let focus = self.chat_widget.fork.previews.draft_focus.as_ref()?;
            hits.iter()
                .find(|hit| hit.owner.is_none() && &hit.attachment == focus)
                .map(|hit| hit.hover)
        }) else {
            return;
        };
        let Some(hit) = hits
            .iter()
            .find(|hit| hit.hover == area && hit.action != Action::CollapseRow)
        else {
            return;
        };
        let Some(index) = frame.image_placements.iter().position(|p| p.area == area) else {
            if hit.action == Action::Remove && hit.owner.is_none() {
                frame.buffer.set_string(
                    hit.area.x,
                    hit.area.y,
                    TRASH,
                    crate::style::secondary_text_style(),
                );
                self.chat_widget.fork.previews.controls.push(hit.clone());
            }
            return;
        };
        let corners = if hit.owner.is_none() {
            Corners::Draft
        } else {
            Corners::Preview
        };
        let placement = &frame.image_placements[index];
        let image_area = Rect::new(0, 0, placement.image.columns, placement.image.rows);
        if Corners::small(image_area) {
            if placement.first_row + usize::from(area.height) != usize::from(image_area.height) {
                return;
            }
            let bounds = if hit.owner.is_some() {
                self.transcript_view.preview_bounds()
            } else {
                let Some(images) = &self.chat_widget.composer_images else {
                    return;
                };
                let viewport = images.draft.viewport.get();
                Rect {
                    height: viewport.height.saturating_add(1),
                    ..viewport
                }
            };
            let mut anchor = area;
            if corners.horizontal(bounds.width) {
                // Align the controls below the tallest sibling in this row.
                for sibling in hits.iter().filter(|other| {
                    other.owner.is_none() == hit.owner.is_none()
                        && other.hover.y == area.y
                        && other.action == Action::Toggle
                }) {
                    anchor.y = anchor
                        .y
                        .max(sibling.hover.bottom().saturating_sub(area.height));
                }
            }
            for (rect, label, action) in corners.below(anchor, bounds) {
                if !toolbar_space(frame, rect, bounds) {
                    break;
                }
                let width = usize::from(rect.width);
                let text = if width < 20 {
                    format!("{label:^width$}")
                } else {
                    format!("{label:width$}")
                };
                frame.buffer.set_string(
                    rect.x,
                    rect.y,
                    text,
                    crate::style::footer_hint_label_style(),
                );
                self.chat_widget.fork.previews.controls.push(Hit {
                    action,
                    area: rect,
                    ..hit.clone()
                });
            }
        } else {
            let viewer = &mut self.chat_widget.fork.previews;
            viewer.overlay.show(frame, index, corners);
            viewer.controls.extend(hits.into_iter().filter(|hit| {
                hit.hover == area && !matches!(hit.action, Action::Toggle | Action::CollapseRow)
            }));
        }
        let viewer = &self.chat_widget.fork.previews;
        let active = viewer
            .state
            .pressed_control()
            .and_then(|pressed| {
                viewer
                    .controls
                    .iter()
                    .find(|button| pressed.same_image(button) && pressed.action == button.action)
            })
            .map(|hit| hit.area)
            .or_else(|| self.hovered_image_button(pointer));
        if let Some(button) = active {
            frame.buffer.set_style(
                button,
                ratatui::style::Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
            );
        }
    }
}

fn toolbar_space(frame: &Frame<'_>, row: Rect, bounds: Rect) -> bool {
    bounds.intersection(frame.area()).intersection(row) == row
        && !frame
            .image_placements
            .iter()
            .any(|p| p.area.intersects(row))
        && row
            .positions()
            .all(|point| frame.buffer[point].symbol().trim().is_empty())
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
        let mut hint = "Loading image";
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
                hint = "Cannot load image";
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
