//! [ag] Keep controls in terminal cells outside the image pixels.
use crate::Action;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

pub const TRASH: &str = "X";
pub const REMOVE: &str = "[X Remove]";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    Hidden,
    Draft,
    Preview,
}

impl Corners {
    pub fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let visible = self != Self::Hidden && !Self::small(area);
        let draft = self == Self::Draft;
        let (remove, external, fullscreen) = (REMOVE, "[Open externally ↗]", "[Full screen]");
        let left = Rect::new(area.x, area.y, remove.width() as u16, 1);
        let right = |y, label: &str| {
            let width = label.width() as u16;
            Rect::new(area.right().saturating_sub(width), y, width, 1)
        };
        let top = right(area.y, external);
        let bottom = right(area.bottom().saturating_sub(1), fullscreen);
        [
            (visible && draft && !left.intersects(top)).then_some((left, remove, Action::Remove)),
            visible.then_some((top, external, Action::External)),
            (visible && !bottom.intersects(top)).then_some((
                bottom,
                fullscreen,
                Action::Fullscreen,
            )),
        ]
        .into_iter()
        .flatten()
    }

    pub fn small(area: Rect) -> bool {
        area.width < 31 || area.height < 4
    }

    fn action_count(self) -> usize {
        match self {
            Self::Draft => 3,
            Self::Preview => 2,
            Self::Hidden => 0,
        }
    }

    fn button_row(self, width: u16) -> Option<([&'static str; 3], u16)> {
        let count = self.action_count();
        if count == 0 {
            return None;
        }
        [
            ["[Open externally]", "[Full screen]", "[Remove]"],
            ["[Open]", "[Full screen]", "[Remove]"],
            ["[Open]", "[Full]", "[Remove]"],
        ]
        .into_iter()
        .find_map(|labels| {
            let needed = labels[..count]
                .iter()
                .map(|label| label.len() as u16)
                .sum::<u16>()
                + count as u16
                - 1;
            (needed <= width).then_some((labels, needed))
        })
    }

    pub fn horizontal(self, width: u16) -> bool {
        self.button_row(width).is_some()
    }

    // PreviewRows already leaves one row between images. Use it as the gap
    // above the buttons and keep transcript text one row below them.
    pub fn extra_rows(self, width: u16) -> u16 {
        if self == Self::Hidden {
            return 0;
        }
        let buttons = if self.horizontal(width) {
            1
        } else {
            self.action_count() as u16
        };
        buttons + u16::from(self == Self::Preview)
    }

    pub fn below(
        self,
        image: Rect,
        bounds: Rect,
    ) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let row = self.button_row(bounds.width);
        let top = image.bottom().saturating_add(1);
        let mut left = image.x;
        let labels = if let Some((labels, width)) = row {
            left = left.min(bounds.right().saturating_sub(width));
            labels
        } else {
            match image.width {
                0..=7 => ["[Open]", "[Full]", "[Del]"],
                8..=12 => ["[Open]", "[Full]", "[Remove]"],
                13..=16 => ["[Open]", "[Full screen]", "[Remove]"],
                _ => ["[Open externally]", "[Full screen]", "[Remove]"],
            }
        };
        let actions = [Action::External, Action::Fullscreen, Action::Remove];
        labels
            .into_iter()
            .zip(actions)
            .take(if Self::small(image) && !image.is_empty() {
                self.action_count()
            } else {
                0
            })
            .enumerate()
            .map(move |(index, (label, action))| {
                let width = label.len() as u16;
                let area = if row.is_some() {
                    let button = Rect::new(left, top, width, 1);
                    left = button.right().saturating_add(1);
                    button
                } else {
                    Rect::new(image.x, top.saturating_add(index as u16), image.width, 1)
                };
                (area, label, action)
            })
    }

    pub fn targets(self, area: Rect) -> impl Iterator<Item = (Rect, Action)> {
        self.buttons(area)
            .map(|(rect, _, action)| (rect, action))
            .chain([(area, Action::Toggle)])
    }

    pub fn strips(self, area: Rect) -> (Rect, Rect) {
        let mut top = Rect { height: 1, ..area };
        let mut bottom = Rect {
            y: area.height - 1,
            ..top
        };
        for (rect, _, action) in self.buttons(area) {
            match action {
                Action::Remove => {
                    top.x = rect.right();
                    top.width -= rect.width;
                }
                Action::External => top.width -= rect.width,
                Action::Fullscreen => bottom.width -= rect.width,
                Action::Toggle | Action::CollapseRow => {}
            }
        }

        (top, bottom)
    }
}

#[derive(Clone, Copy)]
pub struct Lightbox {
    pub viewport: Rect,
    pub image: Rect,
    draft: bool,
}

impl Lightbox {
    pub fn new(viewport: Rect, draft: bool) -> Self {
        let top = u16::from(viewport.height > 1);
        let bottom = u16::from(draft && viewport.height > 2);
        let image = Rect {
            y: viewport.y + top,
            height: viewport.height - top - bottom,
            ..viewport
        };
        Self {
            viewport,
            image,
            draft,
        }
    }

    pub fn buttons(self) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let area = self.viewport;
        let inset = u16::from(area.width >= 4);
        let width = area.width - 2 * inset;
        let left = area.x + inset;
        let header = self.image.y > area.y;
        let (close, open) = [
            ("[← Close (Esc)]", "[Open externally (O) →]"),
            ("[Esc Close]", "[O Open]"),
            ("[Esc]", "[O]"),
        ]
        .into_iter()
        .find(|(a, b)| a.width() + b.width() < usize::from(width))
        .unwrap_or(("←", "→"));
        let remove = ["[X Remove (Del)]", "[Del Remove]", "[Del]"]
            .into_iter()
            .find(|label| label.width() <= usize::from(width))
            .unwrap_or("×");
        [
            (header && width >= 2).then_some((
                Rect::new(left, area.y, close.width() as u16, 1),
                close,
                Action::Toggle,
            )),
            (header && width >= 1).then_some((
                Rect::new(
                    area.right().saturating_sub(inset + open.width() as u16),
                    area.y,
                    open.width() as u16,
                    1,
                ),
                open,
                Action::External,
            )),
            (self.draft && width > 0 && self.image.bottom() < area.bottom()).then_some((
                Rect::new(left, self.image.bottom(), remove.width() as u16, 1),
                remove,
                Action::Remove,
            )),
        ]
        .into_iter()
        .flatten()
    }
}
