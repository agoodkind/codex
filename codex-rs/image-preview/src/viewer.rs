//! [ag] Translate preview input into selection changes and actions for the app.
use super::Action;
use super::Attachment;
use super::Hit;
use super::Lightbox;
use super::Owner;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;

pub enum Event {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste,
}

pub enum Effect {
    Ignored,
    Consumed,
    Redraw,
    CollapseRow(ratatui::layout::Rect),
    Open(Attachment),
    Remove(Attachment, Option<MouseEvent>),
}

#[derive(Default)]
pub struct Viewer {
    expanded: Vec<Hit>,
    escape_target: Option<Hit>,
    pressed: Option<Hit>,
    pub fullscreen: Option<Fullscreen>,
}

pub struct Fullscreen {
    pub source: Attachment,
    pub lightbox: Option<Lightbox>,
    pressed: Option<Action>,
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
}

impl Viewer {
    pub fn pressed_control(&self) -> Option<&Hit> {
        self.pressed.as_ref().filter(|hit| {
            matches!(
                hit.action,
                Action::Widen | Action::Fullscreen | Action::Remove
            )
        })
    }

    pub fn expanded_images(&self) -> impl Iterator<Item = (Owner, Attachment)> + '_ {
        self.expanded
            .iter()
            .filter_map(|hit| Some((hit.owner?, hit.attachment.clone())))
    }

    pub fn expanded_drafts(&self) -> impl Iterator<Item = &Attachment> {
        self.expanded
            .iter()
            .filter(|hit| hit.owner.is_none())
            .map(|hit| &hit.attachment)
    }

    pub fn is_expanded(&self, hit: &Hit) -> bool {
        self.expanded.iter().any(|other| other.same_image(hit))
    }

    pub fn collapse(&mut self, hit: &Hit) -> bool {
        if self
            .escape_target
            .as_ref()
            .is_some_and(|target| target.same_image(hit))
        {
            self.escape_target = None;
        }
        let length = self.expanded.len();
        self.expanded.retain(|other| !other.same_image(hit));
        length != self.expanded.len()
    }

    pub fn activate(&mut self, hit: Hit, mouse: Option<MouseEvent>) -> Effect {
        match hit.action {
            Action::Toggle | Action::Widen => {
                if !self.collapse(&hit) {
                    self.expanded.push(hit);
                }
                Effect::Redraw
            }
            Action::Fullscreen => {
                self.escape_target = Some(hit.clone());
                self.fullscreen = Some(Fullscreen {
                    source: hit.attachment,
                    lightbox: None,
                    pressed: None,
                });
                Effect::Redraw
            }
            Action::External => Effect::Open(hit.attachment.viewer_source()),
            Action::Remove => Effect::Remove(hit.attachment, mouse),
            Action::CollapseRow => Effect::CollapseRow(hit.area),
        }
    }

    pub fn retain_drafts(&mut self, images: &[crate::LocalImageAttachment]) {
        self.expanded.retain(|hit| {
            !matches!(&hit.attachment, Attachment::Draft(image) if !images.contains(image.as_ref()))
        });
    }

    pub fn removed(
        &mut self,
        source: &Attachment,
        remaining: impl Iterator<Item = (crate::LocalImageAttachment, crate::LocalImageAttachment)>,
    ) {
        self.fullscreen = None;
        self.expanded.retain(|hit| hit.attachment != *source);
        self.escape_target = None;
        for (old, new) in remaining {
            if let Some(hit) = self
                .expanded
                .iter_mut()
                .find(|hit| matches!(&hit.attachment, Attachment::Draft(image) if **image == old))
            {
                hit.attachment = Attachment::Draft(std::sync::Arc::new(new));
            }
        }
    }

    pub fn input(&mut self, event: Event, hit: Option<Hit>) -> Effect {
        if self.fullscreen.is_some() {
            return self.fullscreen_input(event);
        }
        if let Event::Key(key) = &event
            && key.kind == KeyEventKind::Press
            && key.code == KeyCode::Esc
        {
            if let Some(target) = self.escape_target.take() {
                return if self.collapse(&target) {
                    Effect::Redraw
                } else {
                    Effect::Consumed
                };
            }
            if self.expanded.pop().is_some() {
                return Effect::Redraw;
            }
        }
        let Event::Mouse(mouse) = event else {
            return Effect::Ignored;
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if mouse.modifiers.is_empty() => {
                self.pressed = hit;
                if self.pressed.is_some() {
                    Effect::Consumed
                } else {
                    Effect::Ignored
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.pressed.is_some() => Effect::Consumed,
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(press) = self.pressed.take() else {
                    return Effect::Ignored;
                };
                let Some(hit) = hit.filter(|hit| {
                    press.attachment == hit.attachment
                        && press.owner == hit.owner
                        && press.action == hit.action
                }) else {
                    return Effect::Consumed;
                };
                self.activate(hit, Some(mouse))
            }
            _ => Effect::Ignored,
        }
    }

    fn fullscreen_input(&mut self, event: Event) -> Effect {
        let Some(view) = &mut self.fullscreen else {
            return Effect::Ignored;
        };
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => match key.code {
                KeyCode::Esc => self.fullscreen = None,
                KeyCode::Left if key.modifiers.is_empty() => self.fullscreen = None,
                KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('r')
                    if key.modifiers.is_empty() && matches!(view.source, Attachment::Draft(_)) =>
                {
                    return Effect::Remove(view.source.clone(), None);
                }
                KeyCode::Right | KeyCode::Char('o') if key.modifiers.is_empty() => {
                    view.pressed = None;
                    return Effect::Open(view.source.clone().viewer_source());
                }
                _ => return Effect::Consumed,
            },
            Event::Mouse(mouse) => {
                let action = view.action_at(mouse.column, mouse.row);
                match mouse.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        view.pressed = mouse.modifiers.is_empty().then_some(action);
                        return Effect::Consumed;
                    }
                    MouseEventKind::Up(MouseButton::Left) => {
                        if view.pressed.take() == Some(action) {
                            match action {
                                Action::Remove => {
                                    return Effect::Remove(view.source.clone(), Some(mouse));
                                }
                                Action::External => {
                                    return Effect::Open(view.source.clone().viewer_source());
                                }
                                Action::Toggle
                                | Action::Widen
                                | Action::Fullscreen
                                | Action::CollapseRow => self.fullscreen = None,
                            }
                        }
                    }
                    _ => return Effect::Consumed,
                }
            }
            _ => return Effect::Consumed,
        }
        Effect::Redraw
    }
}
