//! [ag] Size and render attachments from the original pixels for either chat surface.
mod corners;
use super::TranscriptImage;
use super::local::ImageFile;
use crate::bottom_pane::LocalImageAttachment;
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
    pub(crate) expanded: Option<Attachment>,
    pub(crate) hits: std::cell::RefCell<Vec<Hit>>,
}

impl Draft {
    pub(super) fn layout<'a>(
        &self,
        width: u16,
        height: u16,
        mut images: impl ExactSizeIterator<Item = &'a LocalImageAttachment>,
    ) -> Layout {
        let count = images.len();
        let expanded = match &self.expanded {
            Some(Attachment::Draft(selected)) => {
                images.position(|image| image == selected.as_ref())
            }
            _ => None,
        };
        Layout::new(width, height, count, self.preferred.max(3), expanded)
    }
}
