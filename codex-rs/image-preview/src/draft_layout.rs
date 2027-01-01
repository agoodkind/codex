use crate::Attachment;
use crate::Layout;
use crate::LocalImageAttachment;

/// Both measurement and painting use these two sizes for each draft attachment.
pub struct DraftLayout {
    thumbnail: Layout,
    expanded: Layout,
}

impl DraftLayout {
    pub fn new(width: u16, height: u16, preferred: u16) -> Self {
        let rows = preferred.max(3);
        Self {
            thumbnail: Layout::new(width, height, 1, rows, None),
            expanded: Layout::new(width, height, 1, rows, Some(0)),
        }
    }

    pub fn for_image(&self, image: &LocalImageAttachment, expanded: &[Attachment]) -> Layout {
        if expanded.iter().any(
            |source| matches!(source, Attachment::Draft(selected) if image == selected.as_ref()),
        ) {
            self.expanded
        } else {
            self.thumbnail
        }
    }

    pub fn extents(&self) -> [(u16, u16); 2] {
        [self.thumbnail, self.expanded].map(|layout| (layout.columns, layout.rows))
    }
}
