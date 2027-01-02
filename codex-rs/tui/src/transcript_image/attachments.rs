//! [ag] Size and render attachments from the original pixels for either chat surface.
mod corners;
use super::TranscriptImage;
use super::local::ImageFile;
use crate::image_decode::Preview;
use crate::pets::ImageProtocol;
pub(crate) use codex_image_preview::Action;
pub(crate) use codex_image_preview::Attachment;
pub(crate) use codex_image_preview::Corners;
pub(crate) use codex_image_preview::Hit;
pub(crate) use codex_image_preview::Layout;
pub(crate) use codex_image_preview::Owner;
pub(crate) use codex_image_preview::Surface;
pub(crate) use codex_image_preview::TRASH;
pub(crate) use corners::Overlay;
use ratatui::layout::Rect;
use std::sync::Arc;

pub(crate) fn preview(source: &Attachment) -> Option<Preview> {
    match source {
        Attachment::Draft(image) => ImageFile::at(&image.path)?.read_attachment(),
        Attachment::File(path) => ImageFile::at(path)?.read_attachment(),
        Attachment::Data(_) => crate::image_decode::preview_bytes(&source.embedded_bytes()?).ok(),
    }
}

impl TranscriptImage {
    pub(crate) fn rows_with_controls(&self, interactive: bool, width: u16) -> u16 {
        let area = Rect::new(0, 0, self.columns, self.rows);
        if interactive && Corners::small(area) && !area.is_empty() {
            self.rows
                .saturating_add(1 + Corners::Preview.extra_rows(width))
        } else {
            self.rows
        }
    }

    pub(crate) fn centered_in(&self, area: Rect) -> Rect {
        Rect::new(
            area.x + (area.width - self.columns) / 2,
            area.y + (area.height - self.rows) / 2,
            self.columns,
            self.rows,
        )
    }
}

pub(crate) fn render_attachment(
    preview: &Preview,
    protocol: ImageProtocol,
    cell_size: Option<(u32, u32)>,
    area: Rect,
    surface: Surface,
) -> Option<Arc<TranscriptImage>> {
    let (cell_width, cell_height) =
        cell_size.or_else(|| (protocol != ImageProtocol::Sixel).then_some((8, 16)))?;
    super::composer::TileStyle::render(preview, protocol, (cell_width, cell_height), area, surface)
}

#[derive(Default)]
pub(crate) struct Draft {
    pub(crate) interactive: bool,
    pub(crate) preferred: u16,
    pub(crate) expanded: Vec<Attachment>,
    pub(crate) tiles: std::cell::RefCell<Vec<Hit>>,
    pub(crate) viewport: std::cell::Cell<Rect>,
    pub(crate) content_height: std::cell::Cell<u16>,
    pub(crate) scroll: std::cell::Cell<u16>,
    pub(crate) focus: Option<Attachment>,
    pub(crate) reveal_focus: bool,
    pub(crate) hits: std::cell::RefCell<Vec<Hit>>,
}

impl Draft {
    pub(super) fn corners(&self) -> Corners {
        if self.interactive {
            Corners::Draft
        } else {
            Corners::Hidden
        }
    }

    pub(super) fn legend_height(&self, available: u16) -> u16 {
        if self.focus.is_some() && available >= 7 {
            3
        } else {
            0
        }
    }

    pub(super) fn image_budget(&self, width: u16, available: u16) -> u16 {
        let remaining = available - self.legend_height(available);
        let extra = self.corners().extra_rows(width);
        if remaining >= 4 + extra {
            remaining - extra
        } else {
            remaining
        }
    }

    pub(crate) fn scroll_to(&self, row: u16) {
        let limit = self
            .content_height
            .get()
            .saturating_sub(self.viewport.get().height);
        self.scroll.set(row.min(limit));
    }
}
