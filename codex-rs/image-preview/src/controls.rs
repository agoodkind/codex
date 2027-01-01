//! [ag] Keep controls in terminal cells outside the image pixels.
use crate::Action;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

// Request text presentation even when the terminal has an emoji font.
pub const TRASH: &str = "🗑\u{fe0e}";
pub const REMOVE: &str = "🗑\u{fe0e} Remove";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    Hidden,
    Draft,
    Preview,
}

impl Corners {
    pub fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let visible = self != Self::Hidden && !area.is_empty();
        let draft = self == Self::Draft;
        let (remove, external, fullscreen) = if area.width >= 27 && area.height >= 4 {
            (REMOVE, "Open externally ↗\u{fe0e}", "Full screen ⛶")
        } else {
            (TRASH, "↗\u{fe0e}", "⛶")
        };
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
}

impl Lightbox {
    pub fn new(viewport: Rect, draft: bool) -> Self {
        let top = u16::from(viewport.height > 1);
        let bottom = u16::from(draft && viewport.height > 2);
        let image = Rect::new(
            viewport.x,
            viewport.y + top,
            viewport.width,
            viewport.height - top - bottom,
        );
        Self { viewport, image }
    }

    pub fn buttons(self) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let area = self.viewport;
        let width = |text: &str| text.width() as u16;
        let inset = u16::from(area.width >= 4);
        let available = area.width - 2 * inset;
        let (close, open) = ("← Close", "Open externally →");
        let (close, open) = if width(close) + width(open) < available {
            (close, open)
        } else {
            ("←", "→")
        };
        let remove = if width(REMOVE) <= available {
            REMOVE
        } else {
            TRASH
        };
        let left = area.x + inset;
        let right = area.right().saturating_sub(inset + width(open));
        let header = self.image.y > area.y;
        [
            (header && available >= 2).then_some((
                Rect::new(left, area.y, width(close), 1),
                close,
                Action::Toggle,
            )),
            (header && available >= 1).then_some((
                Rect::new(right, area.y, width(open), 1),
                open,
                Action::External,
            )),
            (self.image.bottom() < area.bottom() && width(remove) <= available).then_some((
                Rect::new(left, self.image.bottom(), width(remove), 1),
                remove,
                Action::Remove,
            )),
        ]
        .into_iter()
        .flatten()
    }
}
