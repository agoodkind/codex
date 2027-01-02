//! [ag] Size corner targets in terminal cells, including optional text beside each icon.
use crate::Action;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

pub const ICON_COLUMNS: u16 = 2;
pub const TRASH: &str = "×";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    Hidden,
    Draft,
    Preview,
}

impl Corners {
    pub fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let visible = self != Self::Hidden && area.width >= 2 * ICON_COLUMNS && area.height >= 2;
        let (widen, fullscreen) = if area.width >= 24 && area.height >= 4 {
            (" Widen", "Full screen ")
        } else if area.width >= 14 && area.height >= 4 {
            (" Widen", "")
        } else {
            ("", "")
        };
        let right = |y, label: &str| {
            let width = ICON_COLUMNS + label.width() as u16;
            Rect::new(area.right().saturating_sub(width), y, width, 1)
        };
        let bottom = area.bottom().saturating_sub(1);
        [
            (visible && self == Self::Draft).then(|| (right(area.y, ""), "", Action::Remove)),
            visible.then(|| {
                (
                    Rect::new(area.x, bottom, ICON_COLUMNS + widen.width() as u16, 1),
                    widen,
                    Action::Widen,
                )
            }),
            visible.then(|| (right(bottom, fullscreen), fullscreen, Action::Fullscreen)),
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
            y: area.bottom().saturating_sub(1),
            ..top
        };
        for (rect, _, action) in self.buttons(area) {
            match action {
                Action::Remove => top.width -= rect.width,
                Action::Widen => {
                    bottom.x = rect.right();
                    bottom.width -= rect.width;
                }
                Action::Fullscreen => bottom.width -= rect.width,
                Action::External | Action::Toggle | Action::CollapseRow => {}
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
        let button_width = |label: &str| ICON_COLUMNS + label.width() as u16;
        let (close, open) = [
            (" Close (Esc)", "Open externally (O) "),
            (" Close", "Open "),
            (" Esc", "O "),
        ]
        .into_iter()
        .find(|(a, b)| button_width(a) + button_width(b) < width)
        .unwrap_or(("", ""));
        let remove = [" Remove (Del)", " Remove", " Del"]
            .into_iter()
            .find(|label| button_width(label) <= width)
            .unwrap_or("");
        let close_width = button_width(close).min(width / 2);
        let open_width = button_width(open).min(width - close_width);
        [
            (header && width >= 2).then_some((
                Rect::new(left, area.y, close_width, 1),
                close,
                Action::Toggle,
            )),
            (header && width >= 1).then_some((
                Rect::new(
                    area.right().saturating_sub(inset + open_width),
                    area.y,
                    open_width,
                    1,
                ),
                open,
                Action::External,
            )),
            (self.draft && width > 0 && self.image.bottom() < area.bottom()).then_some((
                Rect::new(
                    left,
                    self.image.bottom(),
                    button_width(remove).min(width),
                    1,
                ),
                remove,
                Action::Remove,
            )),
        ]
        .into_iter()
        .flatten()
    }
}
