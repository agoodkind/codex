//! [ag] Reserve terminal rows for the controls so image protocols cannot cover the labels.
use super::Action;
use crate::transcript_image::attachments::REMOVE;
use crate::transcript_image::attachments::TRASH;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
pub(super) struct Lightbox {
    pub(super) viewport: Rect,
    pub(super) image: Rect,
}

impl Lightbox {
    pub(super) fn new(viewport: Rect, draft: bool) -> Self {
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

    pub(super) fn buttons(self) -> impl Iterator<Item = (Rect, &'static str, Action)> {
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
