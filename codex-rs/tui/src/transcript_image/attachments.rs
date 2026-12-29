//! [ag] Size and render attachments from the original pixels for either chat surface.
use super::TranscriptImage;
use super::local::ImageFile;
use crate::bottom_pane::LocalImageAttachment;
use crate::image_decode::Preview;
use crate::pets::ImageProtocol;
use base64::Engine;
use ratatui::layout::Rect;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attachment {
    File(Arc<Path>),
    Data(Arc<str>),
}

impl Attachment {
    pub(crate) fn preview(&self) -> Option<Preview> {
        match self {
            Self::File(path) => ImageFile::at(path)?.read_attachment(),
            Self::Data(_) => crate::image_decode::preview_bytes(&self.embedded_bytes()?).ok(),
        }
    }

    pub(crate) fn embedded_bytes(&self) -> Option<Vec<u8>> {
        let Self::Data(data) = self else { return None };
        let (mime, encoded) = data.strip_prefix("data:image/")?.split_once(";base64,")?;
        if mime.is_empty() || encoded.len() > base64::encoded_len(32 * 1024 * 1024, true)? {
            return None;
        }
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Toggle,
    Fullscreen,
    External,
}

#[derive(Clone, Debug)]
pub(crate) struct Hit {
    pub(crate) owner: Option<usize>,
    pub(crate) area: Rect,
    pub(crate) attachment: Attachment,
    pub(crate) action: Action,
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

    pub(crate) fn fit_terminal(
        mut self,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
    ) -> Self {
        if self.expanded
            && protocol == ImageProtocol::Sixel
            && let Some((w, h)) = cell_size
        {
            let edge = crate::image_decode::MAX_PREVIEW_EDGE;
            self.columns = self.columns.min((edge / w.max(1)) as u16);
            self.rows = self.rows.min((edge / h.max(1)) as u16);
            self.height = self.rows + 1;
        }
        self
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

    pub(crate) fn controls(&self, area: Rect) -> Vec<(Rect, &'static str, Action)> {
        if !self.expanded {
            return Vec::new();
        }
        let labels = if area.width >= 27 {
            ["Fullscreen", "Open externally"]
        } else {
            ["Full", "Open"]
        };
        let mut x = area.x;
        labels
            .into_iter()
            .zip([Action::Fullscreen, Action::External])
            .map(|(text, action)| {
                let rect = Rect::new(x, area.y + self.rows, text.len() as u16, 1);
                x = rect.right().saturating_add(2);
                (rect, text, action)
            })
            .collect()
    }
}

pub(crate) fn render_attachment(
    preview: &Preview,
    protocol: ImageProtocol,
    cell_size: Option<(u32, u32)>,
    area: Rect,
) -> Option<Arc<TranscriptImage>> {
    let (cell_width, cell_height) =
        cell_size.or_else(|| (protocol != ImageProtocol::Sixel).then_some((8, 16)))?;
    super::composer::TileStyle::render(preview, protocol, (cell_width, cell_height), area)
}

#[derive(Default)]
pub(crate) struct Draft {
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
            Some(Attachment::File(path)) => images.position(|image| image.path == path.as_ref()),
            _ => None,
        };
        Layout::new(width, height, count, self.preferred.max(3), expanded)
    }
}
