//! [ag] Reserve terminal cells beside the raster so graphics cannot cover the glyphs.
use super::Action;
use crate::sidebar_tab_strip::CLOSE_GLYPH;
use ratatui::layout::Rect;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corners {
    Hidden,
    Draft,
    Preview,
    Lightbox,
    DraftLightbox,
}

impl Corners {
    fn visible(self, area: Rect) -> bool {
        self != Self::Hidden && area.width >= 4 && area.height >= 3
    }

    pub(crate) fn image_area(self, area: Rect) -> Rect {
        if !self.visible(area) {
            return area;
        }
        area.inner(ratatui::layout::Margin::new(1, 0))
    }

    pub(crate) fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let visible = self.visible(area);
        let top = Rect::new(area.right().saturating_sub(1), area.y, 1, 1);
        let bottom = Rect {
            y: area.bottom().saturating_sub(1),
            ..top
        };
        let remove = Rect { x: area.x, ..top };
        [
            (visible && matches!(self, Self::Draft | Self::DraftLightbox)).then_some((
                remove,
                CLOSE_GLYPH,
                Action::Remove,
            )),
            visible.then_some((top, "↗", Action::External)),
            (visible && matches!(self, Self::Preview | Self::Draft)).then_some((
                bottom,
                "⤢",
                Action::Fullscreen,
            )),
        ]
        .into_iter()
        .flatten()
    }
}
