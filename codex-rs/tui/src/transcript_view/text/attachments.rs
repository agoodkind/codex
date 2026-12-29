//! [ag] Sent images share the draft's tile layout. Only the prompt owns selectable text.

use super::TextLayout;
use crate::history_cell::HistoryCell;
use crate::history_cell::UserHistoryCell;
use crate::pets::ImageProtocol;
use crate::transcript_image::PreviewKind;
use crate::transcript_image::attachments::Action;
use crate::transcript_image::attachments::Attachment;
use crate::transcript_image::attachments::Corners;
use crate::transcript_image::attachments::Hit;
use crate::transcript_image::attachments::Layout;
use crate::transcript_view::EntryKey;
use crate::transcript_view::Position;
use crate::transcript_view::TranscriptView;
use crate::transcript_view::image_requests::Request;
use crate::transcript_view::image_requests::Source;
use crate::transcript_view::image_requests::TranscriptImages;
use codex_protocol::models::local_image_label_text;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Default)]
pub(in crate::transcript_view) struct Settings {
    rows: u16,
    expanded: Option<(usize, Attachment)>,
    reveal: bool,
    restore: Option<(Position, Position)>,
}

pub(in crate::transcript_view) struct Strip {
    requests: Vec<Request>,
    // Adding a separator above the prompt leaves this distance unchanged.
    from_bottom: usize,
    height: usize,
    targets: Vec<Target>,
}

struct Target {
    slot: usize,
    tile: Rect,
    area: Rect,
    label: &'static str,
    action: Action,
}

impl UserHistoryCell {
    pub(in crate::transcript_view) fn attachment_at(&self, index: usize) -> Option<Attachment> {
        if let Some(url) = self.remote_image_urls.get(index) {
            return url
                .starts_with("data:image/")
                .then(|| Attachment::Data(Arc::clone(url)));
        }
        let path = self
            .local_image_paths
            .get(index - self.remote_image_urls.len())?;
        Some(Attachment::File(path.as_path().into()))
    }

    fn ordered_attachments(&self) -> Vec<(usize, Attachment)> {
        let count = self.remote_image_urls.len() + self.local_image_paths.len();
        let mut attachments: Vec<_> = (0..count)
            .filter_map(|i| self.attachment_at(i).map(|source| (i, source)))
            .collect();
        if attachments.len() > 1 {
            let positions: HashMap<_, _> = self
                .text_elements
                .iter()
                .filter_map(|element| {
                    Some((
                        element.placeholder(&self.message)?,
                        element.byte_range.start,
                    ))
                })
                .collect();
            attachments.sort_by_cached_key(|(i, _)| {
                positions
                    .get(local_image_label_text(i + 1).as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        attachments
    }
}

impl TranscriptView {
    pub(crate) fn configure_previews(&mut self, rows: u16, expanded: Option<(usize, Attachment)>) {
        let settings = &mut self.cache.previews;
        if settings.rows == rows && settings.expanded == expanded {
            return;
        }
        if let Some((original, adjusted)) = settings.restore.take()
            && self.position == adjusted
        {
            self.position = original;
        }
        settings.rows = rows;
        settings.reveal = expanded.is_some();
        settings.expanded = expanded;
        self.cache.refresh_previews();
    }

    /// Move only as far as needed to reveal the selected image and its controls.
    pub(in crate::transcript_view) fn reveal_expanded_image(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
    ) {
        if !std::mem::take(&mut self.cache.previews.reveal) || self.area.is_empty() {
            return;
        }
        let Some((owner, _)) = &self.cache.previews.expanded else {
            return;
        };
        let key = EntryKey::Cell(*owner);
        let Some(index) = self
            .visible
            .iter()
            .find(|row| row.key == key)
            .map(|row| row.index)
        else {
            return;
        };
        if self.entry_key(cells, index) != key {
            return;
        }
        let Some(layout) = self.layout(cells, index) else {
            return;
        };
        let Some(strip) = &layout.attachments else {
            return;
        };
        let start = layout.text_row_count() - strip.from_bottom;
        let origin = self.start(cells);
        // Leave room for the pinned prompt header.
        let height = self.area.height.saturating_sub(2) as isize;
        let end = self.move_rows(cells, origin.0, origin.1, height);
        let last = start + strip.height.saturating_sub(1);
        let target = if origin > (index, start) {
            (index, start)
        } else if end < (index, last) {
            self.move_rows(cells, index, last, -height)
        } else {
            return;
        };
        if let Some(layout) = self.layout(cells, target.0) {
            let original = self.position;
            self.read_from_row(cells, target.0, target.1, &layout);
            self.cache.previews.restore = Some((original, self.position));
        }
    }

    /// Clip targets to the very rows used by the terminal's image placements.
    pub(crate) fn preview_hits(&self) -> Vec<Hit> {
        let mut hits = Vec::new();
        let mut y = self.rows_area.y;
        for rows in self.visible.chunk_by(|a, b| a.index == b.index) {
            let origin = y;
            y += rows.len() as u16;
            let first = &rows[0];
            let Some(strip) = &first.layout.attachments else {
                continue;
            };
            let start = first.layout.text_row_count() - strip.from_bottom;
            let clip = |rect: Rect| {
                let top = (start + usize::from(rect.top())).max(first.row);
                let end = (start + usize::from(rect.bottom())).min(first.row + rows.len());
                (top < end).then(|| {
                    Rect::new(
                        self.area.x + rect.x,
                        origin + (top - first.row) as u16,
                        rect.width,
                        (end - top) as u16,
                    )
                })
            };
            for target in &strip.targets {
                if let Some(area) = clip(target.area)
                    && let Some(hover) = clip(target.tile)
                    && let Some(attachment) = strip.requests[target.slot].attachment()
                {
                    hits.push(Hit {
                        area,
                        hover,
                        label: target.label,
                        attachment,
                        owner: match first.key {
                            EntryKey::Cell(id) => Some(id),
                            EntryKey::Live => None,
                        },
                        action: target.action,
                    });
                }
            }
        }
        hits
    }
}

impl TextLayout {
    pub(in crate::transcript_view) fn attachment_requests(
        &self,
        rows: Range<usize>,
    ) -> impl Iterator<Item = &Request> {
        self.attachments
            .iter()
            .filter(move |strip| {
                let start = self.rows.len() - strip.from_bottom;
                start < rows.end && rows.start < start + strip.height.max(1)
            })
            .flat_map(|strip| &strip.requests)
    }

    pub(in crate::transcript_view) fn attach_user_images(
        &mut self,
        cell: &Arc<dyn HistoryCell>,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
        viewport: u16,
        settings: &Settings,
        cache: &mut TranscriptImages,
    ) {
        let Some(user) = cell.as_any().downcast_ref::<UserHistoryCell>() else {
            return;
        };
        let attachments = user.ordered_attachments();
        if attachments.is_empty() || self.rows.is_empty() {
            return;
        }
        let expanded = settings
            .expanded
            .as_ref()
            .filter(|(owner, _)| *owner == Arc::as_ptr(cell).cast::<()>() as usize)
            .and_then(|(_, selected)| {
                attachments
                    .iter()
                    .position(|(_, source)| source == selected)
            });
        let width = self.width.saturating_sub(3);
        let layout = Layout::new(
            width,
            viewport / 2,
            attachments.len(),
            settings.rows.max(3),
            expanded,
        );
        let area = Rect::new(2, 0, width, layout.height);
        let first = usize::from(!self.leading_blank_hidden && self.rows.len() > 1);
        let mut strip = Strip {
            requests: Vec::new(),
            from_bottom: self.rows.len() - first,
            height: 0,
            targets: Vec::new(),
        };
        let mut lines = vec![String::new(); usize::from(layout.height)];
        let mut indent = area.x;
        let mut missing = Vec::new();
        for (position, (index, _)) in attachments
            .iter()
            .enumerate()
            .skip(layout.start)
            .take(layout.visible)
        {
            let mut tile = layout.tile(area, position);
            tile.x = indent;
            let inner = Corners::Preview.image_area(tile);
            let request = Request {
                reply: Some(Arc::downgrade(cell)),
                source: Source::User {
                    index: *index,
                    rows: tile.height,
                },
                columns: inner.width,
                kind: PreviewKind::Inline,
                protocol,
                cell_size,
            };
            let slot = strip.requests.len();
            if let Some(image) = cache.fitted(&request, inner.width) {
                let placement = image.centered_in(inner);
                self.embedded_images.push((
                    strip.from_bottom + lines.len() - usize::from(placement.y),
                    placement.x,
                    image,
                ));
                for (rect, label, action) in Corners::Preview
                    .buttons(tile)
                    .chain([(inner, "", Action::Toggle)])
                    .chain(layout.controls(area))
                {
                    strip.targets.push(Target {
                        slot,
                        tile: layout.hover_area(tile),
                        area: rect,
                        label,
                        action,
                    });
                }
            } else if cache.failed_attachment(&request) {
                let label = local_image_label_text(*index + 1);
                missing.push(layout.missing_label(area, &mut tile, slot, &label));
            }
            strip.requests.push(request);
            indent = tile.right().saturating_add(1);
        }
        if !strip.targets.is_empty() {
            let row = &mut lines[usize::from(layout.rows / 2)];
            for (column, label) in missing {
                row.push_str(&" ".repeat(usize::from(column).saturating_sub(row.len())));
                row.push_str(&label);
            }
        }
        if layout.hidden > 0
            && !layout.expanded
            && let Some(line) = lines.first_mut()
        {
            *line = format!("{}+{}", " ".repeat(usize::from(indent)), layout.hidden);
        }
        // Reserve the expanded rows during decoding to anchor the clicked prompt.
        if layout.expanded || !strip.targets.is_empty() || lines.iter().any(|line| !line.is_empty())
        {
            let style = self.rows[first].line.line.style;
            let offset = self.rows[first].source.start;
            strip.height = lines.len();
            strip.from_bottom += strip.height;
            for (index, text) in lines.into_iter().enumerate() {
                self.insert_presentation_row(
                    first + index,
                    offset,
                    0,
                    Line::from(text).style(style).dim(),
                );
            }
            if let Some(control) = &mut self.disclosure_control {
                control.row += strip.height;
            }
        }
        self.attachments = Some(Box::new(strip));
    }
}

#[cfg(test)]
#[path = "attachments_tests.rs"]
mod tests;
