//! [ag] A tool can supply image bytes directly. Never interpret them as a path.
use super::*;
use crate::history_cell::UserHistoryCell;
use crate::transcript_image::attachments::Attachment;
use crate::transcript_image::attachments::Surface;
use crate::transcript_image::attachments::render_attachment;
use ratatui::layout::Rect;

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

#[derive(Clone)]
pub(in crate::transcript_view) enum Source {
    File(Arc<Path>),
    Data(Weak<str>),
    // The request already identifies its owner. Do not retain encoded photos in the cache.
    User { index: usize, rows: u16 },
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Data(a), Self::Data(b)) => Weak::ptr_eq(a, b),
            (
                Self::User { index, rows },
                Self::User {
                    index: other,
                    rows: height,
                },
            ) => index == other && rows == height,
            _ => false,
        }
    }
}

impl Source {
    pub(super) fn file(&self) -> Option<ImageFile> {
        match self {
            Self::File(path) => ImageFile::at(path),
            Self::Data(_) | Self::User { .. } => None,
        }
    }
}

impl Request {
    pub(super) fn independent_of_workspace(&self) -> bool {
        self.kind == PreviewKind::Generated
            || matches!(self.source, Source::Data(_))
            || matches!(self.attachment(), Some(Attachment::Data(_)))
    }

    pub(in crate::transcript_view) fn attachment(&self) -> Option<Attachment> {
        match &self.source {
            Source::User { index, .. } => {
                let cell = self.reply.as_ref()?.upgrade()?;
                let user = cell.as_any().downcast_ref::<UserHistoryCell>()?;
                user.attachment_at(*index)
            }
            Source::File(path) => Some(Attachment::File(Arc::clone(path))),
            Source::Data(data) => Some(Attachment::Data(data.upgrade()?)),
        }
    }

    pub(super) fn tile_pixels(&self) -> Option<Pixels> {
        let rows = match self.source {
            Source::User { rows, .. } => rows,
            _ => self.tile?.layout.rows,
        };
        let file = self.source.file();
        let tile = Rect::new(0, 0, self.columns, rows);
        let fitted = self
            .attachment()
            .and_then(|attachment| crate::transcript_image::attachments::preview(&attachment))
            .and_then(|preview| {
                render_attachment(
                    &preview,
                    self.protocol,
                    self.cell_size,
                    tile,
                    Surface::Inline,
                )
            })
            .map(|image| (self.columns, image));
        Some(Pixels {
            file,
            preview: None,
            fitted,
        })
    }

    pub(super) fn inline_preview(&self) -> Option<PreparedImage> {
        let bytes = self.attachment()?.embedded_bytes()?;
        let preview =
            crate::image_decode::decode_preview(&bytes, image::guess_format(&bytes).ok()?).ok()?;
        PreparedImage::fit_for_cells(
            &preview,
            self.columns,
            self.protocol,
            self.kind,
            self.cell_size,
        )
    }
}
