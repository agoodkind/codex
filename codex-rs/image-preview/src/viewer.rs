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
    Open(Attachment),
    Remove(Attachment, MouseEvent),
}

#[derive(Default)]
pub struct Viewer {
    selection: Option<Hit>,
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
    pub fn selected_image(&self) -> Option<(Owner, Attachment)> {
        let hit = self.selection.as_ref()?;
        Some((hit.owner?, hit.attachment.clone()))
    }

    pub fn selected_draft(&self) -> Option<&Attachment> {
        self.selection
            .as_ref()
            .filter(|hit| hit.owner.is_none())
            .map(|hit| &hit.attachment)
    }

    pub fn removed(&mut self, source: &Attachment) {
        self.fullscreen = None;
        if self
            .selection
            .as_ref()
            .is_some_and(|hit| hit.attachment == *source)
        {
            self.selection = None;
        }
    }

    pub fn input(&mut self, event: Event, hit: Option<Hit>) -> Effect {
        if self.fullscreen.is_some() {
            return self.fullscreen_input(event);
        }
        if let Event::Key(key) = &event
            && key.kind == KeyEventKind::Press
            && key.code == KeyCode::Esc
            && self.selection.take().is_some()
        {
            return Effect::Redraw;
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
                match hit.action {
                    Action::Toggle => {
                        let selected = self.selection.as_ref().is_some_and(|old| {
                            old.owner == hit.owner && old.attachment == hit.attachment
                        });
                        self.selection = (!selected).then_some(hit);
                        Effect::Redraw
                    }
                    Action::Fullscreen => {
                        self.fullscreen = Some(Fullscreen {
                            source: hit.attachment,
                            lightbox: None,
                            pressed: None,
                        });
                        Effect::Redraw
                    }
                    Action::External => Effect::Open(hit.attachment.viewer_source()),
                    Action::Remove => Effect::Remove(hit.attachment, mouse),
                }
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
                KeyCode::Right if key.modifiers.is_empty() => {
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
                                    return Effect::Remove(view.source.clone(), mouse);
                                }
                                Action::External => {
                                    return Effect::Open(view.source.clone().viewer_source());
                                }
                                Action::Toggle | Action::Fullscreen => self.fullscreen = None,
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
