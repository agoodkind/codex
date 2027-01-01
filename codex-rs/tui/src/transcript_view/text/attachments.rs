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
use crate::transcript_image::attachments::Owner;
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
    pub(in crate::transcript_view) rows: u16,
    pub(in crate::transcript_view) viewport: u16,
    pub(in crate::transcript_view) expanded: Vec<(Owner, Attachment)>,
    reveal: Option<Owner>,
    restore: Option<(Owner, Position, Position)>,
}

pub(in crate::transcript_view) struct Strip {
    requests: Vec<Request>,
    tiles: Vec<Rect>,
    // Adding a separator above the prompt leaves this distance unchanged.
    from_bottom: usize,
    height: usize,
    targets: Vec<Target>,
}

struct Target {
    slot: usize,
    tile: Rect,
    area: Rect,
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
    pub(crate) fn configure_previews(&mut self, rows: u16, expanded: Vec<(Owner, Attachment)>) {
        let settings = &mut self.cache.images.previews;
        if settings.rows == rows && settings.expanded == expanded {
            return;
        }
        if let Some((owner, original, adjusted)) = settings.restore
            && !expanded
                .iter()
                .any(|(expanded_owner, _)| *expanded_owner == owner)
        {
            settings.restore = None;
            if self.position == adjusted {
                self.position = original;
            }
        }
        settings.rows = rows;
        settings.reveal = expanded
            .iter()
            .find(|entry| !settings.expanded.contains(entry))
            .map(|(owner, _)| *owner);
        settings.expanded = expanded;
        self.cache.refresh_previews();
    }

    /// Move only as far as needed to reveal the selected image and its controls.
    pub(in crate::transcript_view) fn reveal_expanded_image(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
    ) {
        if self.area.is_empty() {
            return;
        }
        let Some(owner) = self.cache.images.previews.reveal else {
            return;
        };
        let key = owner.cell.map_or(EntryKey::Live, EntryKey::Cell);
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
        let (start, height) = if let Some(strip) = &layout.attachments {
            let Some(tile) = strip.tiles.get(owner.slot) else {
                return;
            };
            (
                layout.text_row_count() - strip.from_bottom + usize::from(tile.y),
                usize::from(tile.height),
            )
        } else {
            // Wait for the expanded raster before scrolling to its last row.
            let Some((start, height)) =
                super::images::chat_regions(&layout).find_map(|(row, _, image, request)| {
                    let tile = request.tile?;
                    (tile.owner == owner).then_some((row, usize::from(image.rows)))
                })
            else {
                return;
            };
            (start, height)
        };
        self.cache.images.previews.reveal = None;
        let last = start + height.saturating_sub(1);
        let origin = self.start(cells);
        // Leave room for the pinned prompt header.
        let height = self.area.height.saturating_sub(2) as isize;
        let end = self.move_rows(cells, origin.0, origin.1, height);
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
            self.cache.images.previews.restore = Some((owner, original, self.position));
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
            let clip = |start: usize, rect: Rect| {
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
            for (start, indent, image, request) in super::images::chat_regions(&first.layout) {
                let Some(tile) = request.tile else { continue };
                if !image.fits(self.area.width.saturating_sub(indent), self.cell_size) {
                    continue;
                }
                let area = Rect::new(indent, 0, image.columns, image.rows);
                let Some(hover) = clip(start, area) else {
                    continue;
                };
                let Some(attachment) = request.attachment() else {
                    continue;
                };
                for (rect, action) in Corners::Preview.targets(area) {
                    if let Some(area) = clip(start, rect) {
                        hits.push(Hit {
                            area,
                            hover,
                            attachment: attachment.clone(),
                            owner: Some(tile.owner),
                            action,
                        });
                    }
                }
                let blank = Rect::new(
                    area.right(),
                    0,
                    self.area.width.saturating_sub(area.right()),
                    area.height,
                );
                if tile.layout.expanded
                    && !blank.is_empty()
                    && let Some(area) = clip(start, blank)
                {
                    hits.push(Hit {
                        area,
                        hover,
                        attachment,
                        owner: Some(tile.owner),
                        action: Action::CollapseRow,
                    });
                }
            }
            let Some(strip) = &first.layout.attachments else {
                continue;
            };
            let start = first.layout.text_row_count() - strip.from_bottom;
            for target in &strip.targets {
                if let Some(area) = clip(start, target.area)
                    && let Some(hover) = clip(start, target.tile)
                    && let Some(attachment) = strip.requests[target.slot].attachment()
                {
                    hits.push(Hit {
                        area,
                        hover,
                        attachment,
                        owner: Some(Owner {
                            cell: match first.key {
                                EntryKey::Cell(id) => Some(id),
                                EntryKey::Live => None,
                            },
                            slot: target.slot,
                        }),
                        action: target.action,
                    });
                }
            }
        }
        hits
    }
}

impl TextLayout {
    pub(in crate::transcript_view) fn has_previews(&self) -> bool {
        self.attachments.is_some() || self.has_markdown_images || self.tool_image.is_some()
    }

    pub(in crate::transcript_view) fn attachment_requests(
        &self,
        rows: Range<usize>,
    ) -> impl Iterator<Item = &Request> {
        self.attachments.iter().flat_map(move |strip| {
            let start = self.rows.len() - strip.from_bottom;
            let rows = rows.clone();
            strip
                .requests
                .iter()
                .zip(&strip.tiles)
                .filter_map(move |(request, tile)| {
                    let top = start + usize::from(tile.y);
                    let bottom = top + usize::from(tile.height);
                    (top < rows.end && rows.start < bottom).then_some(request)
                })
        })
    }

    pub(in crate::transcript_view) fn attach_user_images(
        &mut self,
        cell: &Arc<dyn HistoryCell>,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
        viewport: u16,
        cache: &mut TranscriptImages,
    ) {
        let Some(user) = cell.as_any().downcast_ref::<UserHistoryCell>() else {
            return;
        };
        let attachments = user.ordered_attachments();
        if attachments.is_empty() || self.rows.is_empty() {
            return;
        }
        let preferred_rows = cache.previews.rows.max(3);
        let width = self.width.saturating_sub(3);
        let first = usize::from(!self.leading_blank_hidden && self.rows.len() > 1);
        let mut strip = Strip {
            requests: Vec::new(),
            tiles: Vec::new(),
            from_bottom: self.rows.len() - first,
            height: 0,
            targets: Vec::new(),
        };
        let mut rows = codex_image_preview::PreviewRows::new(width);
        let mut rendered = Vec::new();
        let mut tiles = Vec::new();
        let mut missing = Vec::new();
        let mut pending = false;
        let cell_id = Arc::as_ptr(cell).cast::<()>() as usize;
        for (slot, (index, source)) in attachments.iter().enumerate() {
            let expanded = cache.previews.expanded.iter().any(|(owner, selected)| {
                owner.cell == Some(cell_id) && owner.slot == slot && source == selected
            });
            let layout = Layout::new(
                width,
                viewport / 2,
                1,
                preferred_rows,
                expanded.then_some(0),
            );
            let request = Request {
                tile: None,
                reply: Some(Arc::downgrade(cell)),
                source: Source::User {
                    index: *index,
                    rows: layout.rows,
                },
                columns: layout.columns,
                kind: PreviewKind::Inline,
                protocol,
                cell_size,
            };
            let image = cache.fitted(&request, layout.columns);
            let failed = cache.failed_attachment(&request);
            let (mut columns, height) = image
                .as_ref()
                .map_or((layout.columns, layout.rows), |image| {
                    (image.columns, image.rows)
                });
            if failed && columns > 0 {
                columns = columns.max((local_image_label_text(index + 1).len() as u16).min(width));
            }
            let mut tile = rows.place(columns, height);
            tile.x += 2;
            if let Some(image) = image {
                for (area, action) in Corners::Preview.targets(tile) {
                    strip.targets.push(Target {
                        slot,
                        tile,
                        area,
                        action,
                    });
                }
                rendered.push((tile, image));
            } else if failed && columns > 0 {
                let mut label = local_image_label_text(index + 1);
                if label.len() > usize::from(columns) {
                    label = label.replace("Image ", "");
                }
                label.truncate(usize::from(columns));
                missing.push((tile, label));
            }
            pending |= !failed && layout.visible != 0;
            tiles.push((
                Rect {
                    x: tile.x - 2,
                    ..tile
                },
                layout.expanded,
            ));
            strip.requests.push(request);
            strip.tiles.push(tile);
        }
        for (slot, mut area) in codex_image_preview::collapse_targets(&tiles, width) {
            area.x += 2;
            let mut tile = tiles[slot].0;
            tile.x += 2;
            strip.targets.push(Target {
                slot,
                tile,
                area,
                action: Action::CollapseRow,
            });
        }
        let mut lines = vec![String::new(); usize::from(rows.height().saturating_add(1))];
        for (tile, image) in rendered {
            self.embedded_images.push((
                strip.from_bottom + lines.len() - usize::from(tile.y),
                tile.x,
                image,
            ));
        }
        for (tile, label) in missing {
            let line = &mut lines[usize::from(tile.y + tile.height / 2)];
            line.push_str(&" ".repeat(usize::from(tile.x).saturating_sub(line.len())));
            line.push_str(&label);
        }
        if rows.height() > 0 && pending {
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
