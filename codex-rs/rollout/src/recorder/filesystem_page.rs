use super::SortDirection;
use super::ThreadSortKey;
use super::ThreadsPage;

pub(super) fn truncate_fs_page(
    mut page: ThreadsPage,
    page_size: usize,
    sort_key: ThreadSortKey,
) -> ThreadsPage {
    if page.items.len() <= page_size {
        return page;
    }
    page.items.truncate(page_size);
    page.next_cursor = page
        .items
        .last()
        .and_then(|item| item.filesystem_cursor(sort_key));
    page
}

pub(super) fn page_from_filesystem_scan(
    page: ThreadsPage,
    sort_direction: SortDirection,
    page_size: usize,
    sort_key: ThreadSortKey,
) -> ThreadsPage {
    match sort_direction {
        SortDirection::Asc if sort_key != ThreadSortKey::RecencyAt => page,
        SortDirection::Asc | SortDirection::Desc => truncate_fs_page(page, page_size, sort_key),
    }
}
