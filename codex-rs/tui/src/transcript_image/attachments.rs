//! [ag] Size and render attachments from the original pixels for either chat surface.
mod corners;
mod icons; // [ag] Render the bundled SVG controls over image pixels.
use super::TranscriptImage;
use super::local::ImageFile;
use crate::bottom_pane::LocalImageAttachment;
use crate::image_decode::Preview;
use crate::pets::ImageProtocol;
use base64::Engine;
pub(crate) use corners::Corners;
pub(crate) use corners::Overlay;
use ratatui::layout::Rect;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attachment {
    // Multiple placeholders can refer to the same file.
    Draft(Arc<LocalImageAttachment>),
    File(Arc<Path>),
    Data(Arc<str>),
}

impl Attachment {
    pub(crate) fn viewer_source(self) -> Self {
        match self {
            Self::Draft(image) => Self::File(image.path.as_path().into()),
            source => source,
        }
    }

    pub(crate) fn preview(&self) -> Option<Preview> {
        match self {
            Self::Draft(image) => ImageFile::at(&image.path)?.read_attachment(),
            Self::File(path) => ImageFile::at(path)?.read_attachment(),
            Self::Data(_) => crate::image_decode::preview_bytes(&self.embedded_bytes()?).ok(),
        }
    }

    pub(crate) fn embedded_bytes(&self) -> Option<Vec<u8>> {
        let Self::Data(data) = self else { return None };
        // Tool results can supply raw base64 instead of a data URL.
        let encoded = if let Some(url) = data.strip_prefix("data:image/") {
            let (mime, payload) = url.split_once(";base64,")?;
            if mime.is_empty() {
                return None;
            }
            payload
        } else {
            data.as_ref()
        };
        if encoded.len() > base64::encoded_len(32 * 1024 * 1024, true)? {
            return None;
        }
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Remove,
    Toggle,
    Fullscreen,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    // Live tool groups do not have a history cell yet.
    pub(crate) cell: Option<usize>,
    pub(crate) slot: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Hit {
    pub(crate) owner: Option<Owner>,
    pub(crate) area: Rect,
    pub(crate) attachment: Attachment,
    pub(crate) action: Action,
    pub(crate) hover: Rect,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) height: u16,
    pub(crate) visible: usize,
    pub(crate) hidden: usize,
    pub(crate) columns: u16,
    pub(crate) rows: u16,
    pub(crate) start: usize,
    pub(crate) expanded: bool,
}

impl Layout {
    pub(crate) fn new(
        width: u16,
        max_height: u16,
        count: usize,
        preferred_rows: u16,
        expanded: Option<usize>,
    ) -> Self {
        if count == 0 || max_height < 2 {
            return Self::default();
        }
        if let Some(start) = expanded.filter(|&i| i < count && width >= 12 && max_height >= 4) {
            let rows = (max_height - 1).min(24);
            return Self {
                height: rows + 1,
                visible: 1,
                columns: width.min(96),
                rows,
                start,
                expanded: true,
                ..Self::default()
            };
        }
        let mut layout = Self::default();
        for rows in [9, 6, 3] {
            if rows > preferred_rows || rows >= max_height {
                continue;
            }
            let columns = 2 * rows;
            let mut visible = count.min((usize::from(width) + 1) / usize::from(columns + 1));
            while visible > 0 && visible < count {
                let badge = 2 + (count - visible).ilog10() as usize;
                if visible * usize::from(columns + 1) + badge <= usize::from(width) {
                    break;
                }
                visible -= 1;
            }
            if visible > layout.visible {
                layout = Self {
                    height: rows + 1,
                    visible,
                    hidden: count - visible,
                    columns,
                    rows,
                    ..Self::default()
                };
            }
            if visible == count {
                break;
            }
        }
        // Keep the count for narrow panes. Short panes reserve the footer first.
        if layout.visible == 0
            && (max_height >= 4 || width < 6)
            && u32::from(width) >= 2 + count.ilog10()
        {
            layout.height = 2;
            layout.hidden = count;
        }
        layout
    }

    /// Use spare columns for a single-line label without displacing a visible thumbnail.
    pub(crate) fn missing_label(
        &self,
        area: Rect,
        tile: &mut Rect,
        index: usize,
        label: &str,
    ) -> (u16, String) {
        let remaining = self.visible.saturating_sub(index + 1);
        let badge = if self.hidden > 0 {
            3 + self.hidden.ilog10() as usize
        } else {
            0
        };
        let reserved = remaining * usize::from(self.columns + 1) + badge;
        let room = usize::from(area.right().saturating_sub(tile.x)).saturating_sub(reserved);
        let text = if label.len() <= room {
            label.to_owned()
        } else {
            label.replace("Image ", "")
        };
        let len = text.len() as u16;
        tile.width = tile.width.max(len.min(room as u16));
        (tile.x + tile.width.saturating_sub(len) / 2, text)
    }

    pub(crate) fn tile(&self, area: Rect, index: usize) -> Rect {
        Rect::new(
            area.x + (index - self.start) as u16 * (self.columns + 1),
            area.y,
            self.columns,
            self.rows,
        )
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    Inline,
    Lightbox,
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
