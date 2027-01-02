//! [ag] Manage attachment identity, selection and terminal preview layout.
use base64::Engine;
use ratatui::layout::Rect;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

mod controls;
mod draft_layout;
mod draft_navigation;
pub mod heif; // [ag]
mod sizing;
#[cfg(test)]
mod tests;
mod viewer;

/// A full-screen or HEIF pixel buffer can contain a 48 megapixel image with alpha.
pub const MAX_PIXEL_BYTES: usize = 192 * 1024 * 1024;

pub use controls::Corners;
pub use controls::ICON_COLUMNS;
pub use controls::Lightbox;
pub use controls::TRASH;
pub use draft_layout::DraftLayout;
pub use draft_navigation::DraftNavigation;
pub use draft_navigation::draft_navigation;
pub use sizing::Layout;
pub use sizing::PreviewRows;
pub use sizing::Surface;
pub use sizing::Tile;
pub use sizing::WIDTH;
pub use sizing::collapse_targets;
pub use viewer::Effect;
pub use viewer::Event;
pub use viewer::Fullscreen;
pub use viewer::Viewer;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LocalImageAttachment {
    pub placeholder: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attachment {
    // Multiple placeholders can refer to the same file.
    Draft(Arc<LocalImageAttachment>),
    File(Arc<Path>),
    Data(Arc<str>),
}

impl Attachment {
    pub fn viewer_source(self) -> Self {
        match self {
            Self::Draft(image) => Self::File(image.path.as_path().into()),
            source => source,
        }
    }

    pub fn embedded_bytes(&self) -> Option<Vec<u8>> {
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
pub enum Action {
    Remove,
    Toggle,
    Widen,
    CollapseRow,
    Fullscreen,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    // Live tool groups do not have a history cell yet.
    pub cell: Option<usize>,
    pub slot: usize,
}

impl Owner {
    /// An expanded preview must still reference the attachment selected in this slot.
    pub fn layout(
        self,
        width: u16,
        viewport: u16,
        preferred_rows: u16,
        expanded: &[(Owner, Attachment)],
        matches_attachment: impl Fn(&Attachment) -> bool,
    ) -> Layout {
        let selected = expanded
            .iter()
            .any(|(owner, source)| *owner == self && matches_attachment(source));
        Layout::new(
            width,
            viewport / 2,
            1,
            preferred_rows,
            selected.then_some(0),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub owner: Option<Owner>,
    pub area: Rect,
    pub attachment: Attachment,
    pub action: Action,
    pub hover: Rect,
}

impl Hit {
    pub fn same_image(&self, other: &Self) -> bool {
        self.owner == other.owner && self.attachment == other.attachment
    }
}
