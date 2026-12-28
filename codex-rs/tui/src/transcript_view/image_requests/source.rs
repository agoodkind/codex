//! [ag] A tool can supply image bytes directly. Never interpret them as a path.
use super::*;
use base64::Engine;

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

#[derive(Clone)]
pub(in crate::transcript_view) enum Source {
    File(Arc<Path>),
    Data(Weak<str>),
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Data(a), Self::Data(b)) => Weak::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Source {
    pub(super) fn file(&self) -> Option<ImageFile> {
        match self {
            Self::File(path) => ImageFile::at(path),
            Self::Data(_) => None,
        }
    }
}

impl Request {
    pub(super) fn independent_of_workspace(&self) -> bool {
        self.kind == PreviewKind::Generated || matches!(self.source, Source::Data(_))
    }

    pub(super) fn inline_preview(&self) -> Option<PreparedImage> {
        let Source::Data(data) = &self.source else {
            return None;
        };
        let data = data.upgrade()?;
        let bytes = if data.starts_with("data:image/") {
            data.split_once(";base64,")?.1
        } else {
            data.as_ref()
        };
        if bytes.len() > base64::encoded_len(32 * 1024 * 1024, true)? {
            return None;
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(bytes)
            .ok()?;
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
