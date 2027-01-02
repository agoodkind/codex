//! [ag] The picker measures gaps between visible groups as part of the following row.
use super::ListSelectionView;
use super::SelectionItem;

impl SelectionItem {
    pub(crate) fn grouped(groups: impl IntoIterator<Item = Vec<Self>>) -> Vec<Self> {
        let mut items = Vec::new();
        for (group, mut rows) in groups.into_iter().enumerate() {
            for row in &mut rows {
                row.group = group;
            }
            items.append(&mut rows);
        }
        items
    }
}

impl ListSelectionView {
    /// Tabs already separate the header from the search field.
    pub(super) fn effective_header_gap(&self) -> u16 {
        if self.search_field_visible() && !self.tabs_enabled() {
            self.header_gap.max(1)
        } else {
            self.header_gap
        }
    }

    pub(super) fn group_gap(&self, visible_index: usize, item: &SelectionItem) -> bool {
        item.is_back()
            || visible_index.checked_sub(1).is_some_and(|previous| {
                self.active_items()[self.filtered_indices[previous]].group != item.group
            })
    }
}
