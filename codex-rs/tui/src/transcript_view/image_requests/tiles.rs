//! [ag] Identify each image by its position even when a reply repeats a file.
use super::Request;
use super::TranscriptImages;
use crate::transcript_image::attachments::Layout;
use crate::transcript_image::attachments::Owner;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::transcript_view) struct Tile {
    pub(in crate::transcript_view) owner: Owner,
    pub(in crate::transcript_view) layout: Layout,
}

impl TranscriptImages {
    pub(in crate::transcript_view) fn size_preview(
        &self,
        request: &mut Request,
        slot: usize,
        width: u16,
    ) -> u16 {
        let settings = &self.previews;
        // Document views without chat controls keep their original image dimensions.
        if settings.rows == 0 {
            return width;
        }
        let owner = Owner {
            cell: request
                .reply
                .as_ref()
                .map(|cell| cell.as_ptr().cast::<()>() as usize),
            slot,
        };
        let layout = owner.layout(
            width,
            settings.viewport,
            settings.rows,
            &settings.expanded,
            |source| request.attachment().as_ref() == Some(source),
        );
        request.tile = Some(Tile { owner, layout });
        request.columns = layout.columns;
        request.columns
    }
}
