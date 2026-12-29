//! Load local images off the draw thread, only for visible replies and tool cells.

use std::path::Path;
use std::sync::Arc;
use std::sync::Weak;

use crate::history_cell::HistoryCell;
use crate::pets::ImageProtocol;
use crate::transcript_image::PreparedImage;
use crate::transcript_image::PreviewKind;
use crate::transcript_image::TranscriptImage;
use crate::transcript_image::background::ImageLoader;
use crate::transcript_image::local::ImageFile;
use crate::tui::FrameRequester;

// One bounded decoder in flight per view. Keep misses too, so an unavailable
// preview never causes a redraw loop. A new reply can reuse the same filename.
const CACHE_SIZE: usize = 32;

mod source; // [ag] Decode inline images without opening a file.
pub(super) use source::Source;
mod tiles; // [ag] Use the composer layout for interactive transcript images.
use tiles::Tile;

#[derive(Clone)]
pub(super) struct Request {
    pub(super) reply: Option<Weak<dyn HistoryCell>>,
    pub(super) source: Source,
    pub(super) tile: Option<Tile>,
    pub(super) columns: u16,
    pub(super) kind: PreviewKind,
    pub(super) protocol: ImageProtocol,
    pub(super) cell_size: Option<(u32, u32)>,
}

impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        let owner_matches = match (&self.reply, &other.reply) {
            (Some(a), Some(b)) => a.ptr_eq(b),
            (None, None) => true,
            _ => false,
        };
        owner_matches
            && self.source == other.source
            && self.tile.map(|tile| tile.layout) == other.tile.map(|tile| tile.layout)
            && self.columns == other.columns
            && self.kind == other.kind
            && self.protocol == other.protocol
            && self.cell_size == other.cell_size
    }
}

struct Pixels {
    file: Option<ImageFile>,
    preview: Option<PreparedImage>,
    fitted: Option<(u16, Arc<TranscriptImage>)>,
}

#[derive(Default)]
pub(super) struct TranscriptImages {
    pub(super) previews: super::text::attachments::Settings,
    cache: Vec<(Request, Pixels)>,
    loading: ImageLoader<(Request, Pixels)>,
}

impl TranscriptImages {
    fn get(&self, request: &Request) -> Option<&Pixels> {
        let (_, image) = self.cache.iter().find(|(key, _)| key == request)?;
        Some(image)
    }

    pub(super) fn failed_attachment(&self, request: &Request) -> bool {
        self.get(request)
            .is_some_and(|pixels| pixels.fitted.is_none())
    }

    pub(super) fn fitted(
        &mut self,
        request: &Request,
        columns: u16,
    ) -> Option<Arc<TranscriptImage>> {
        let pixels = self.get(request)?;
        // Check for edits on relayout only after the owning cell has authorized a read.
        if request.kind != PreviewKind::Inline && pixels.file != request.source.file() {
            self.cache.retain(|(key, _)| key != request);
            return None;
        }
        let (_, pixels) = self.cache.iter_mut().find(|(key, _)| key == request)?;
        if let Some((width, image)) = &pixels.fitted
            && *width == columns
        {
            return Some(Arc::clone(image));
        }
        let image = pixels
            .preview
            .as_ref()?
            .for_columns(columns, request.kind)?;
        pixels.fitted = Some((columns, Arc::clone(&image)));
        Some(image)
    }

    /// Return the cell whose cached text layout can now include a preview.
    pub(super) fn poll(&mut self) -> Option<Weak<dyn HistoryCell>> {
        let (request, pixels) = self.loading.poll()?;
        // [ag] A user thumbnail arrives at its final size.
        let updated = if pixels.preview.is_some()
            || pixels.fitted.is_some()
            || matches!(request.source, Source::User { .. })
        {
            request.reply.clone()
        } else {
            None
        };
        self.cache.push((request, pixels));
        updated
    }

    pub(super) fn request<'a>(
        &mut self,
        visible: impl Iterator<Item = &'a Request>,
        frames: &FrameRequester,
        local_workspace: impl Future<Output = bool> + Send + 'static,
    ) {
        if self.loading.is_loading() {
            return;
        }
        // Generated artifacts live on the daemon host. The other paths belong
        // to the executor and need a check of this thread’s workspace.
        let denied = self.loading.recently_denied();
        // A held layout records its missing size so it can refresh when
        // dimensions arrive. Only start decoding once the raster can fit.
        let visible: Vec<_> = visible
            .filter(|r| r.tile.is_none_or(|tile| tile.layout.visible > 0))
            .filter(|r| r.protocol != ImageProtocol::Sixel || r.cell_size.is_some())
            .collect();
        let Some(&request) = visible
            .iter()
            .find(|r| (!denied || r.independent_of_workspace()) && self.get(r).is_none())
        else {
            return;
        };
        if self.cache.len() >= CACHE_SIZE {
            // Never evict another preview on screen just to request it again next frame.
            let offscreen = self
                .cache
                .iter()
                .position(|(key, _)| !visible.contains(&key));
            let Some(index) = offscreen else { return };
            self.cache.remove(index);
        }
        let request = request.clone();
        let generated = request.independent_of_workspace();
        let allowed = async move { generated || local_workspace.await };
        self.loading.start(frames, allowed, move || {
            if let Some(pixels) = request.tile_pixels() {
                // [ag] Decode tiles only after the workspace check.
                return (request, pixels);
            }
            let file = request
                .reply
                .as_ref()
                .and_then(Weak::upgrade)
                .and_then(|_| request.source.file());
            let preview = file.as_ref().and_then(|file| {
                PreparedImage::load_for_cells(
                    file,
                    request.columns,
                    request.protocol,
                    request.kind,
                    request.cell_size,
                )
            });
            let preview = preview.or_else(|| request.inline_preview());
            (
                request,
                Pixels {
                    file,
                    preview,
                    fitted: None,
                },
            )
        });
    }
}
