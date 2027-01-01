//! Draw color emoji over the boundary between two terminal rows.

use crate::history_cell::HistoryCell;
use crate::history_cell::UserHistoryCell;
use crate::pets::ImageProtocol;
use crate::transcript_image::ImagePlacement;
use crate::transcript_image::TranscriptImage;
use image::RgbaImage;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;
use std::collections::VecDeque;
use std::sync::Arc;

mod macos;

const CACHE_SIZE: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    emoji: &'static str,
    columns: u16,
    cell_size: (u32, u32),
}

#[derive(Default)]
pub(super) struct Reactions {
    cache: VecDeque<(Key, Option<Arc<TranscriptImage>>)>,
    placements: Vec<ImagePlacement>,
}

impl Reactions {
    pub(super) fn clear_placements(&mut self) {
        self.placements.clear();
    }

    pub(super) fn placements(&self) -> impl Iterator<Item = ImagePlacement> + '_ {
        self.placements.iter().map(ImagePlacement::registration)
    }

    fn image(&mut self, key: Key) -> Option<Arc<TranscriptImage>> {
        if let Some(index) = self.cache.iter().position(|(cached, _)| *cached == key) {
            let hit = self.cache.remove(index)?;
            let image = hit.1.clone();
            self.cache.push_back(hit);
            return image;
        }
        let (cell_width, cell_height) = key.cell_size;
        let image = macos::raster(key.emoji).and_then(|glyph| {
            let width = cell_width.checked_mul(u32::from(key.columns))?;
            let height = cell_height.checked_mul(2)?;
            if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 262_144 {
                return None;
            }
            let glyph = image::DynamicImage::ImageRgba8(glyph)
                .resize(width, cell_height, image::imageops::FilterType::Triangle)
                .into_rgba8();
            let mut pixels = RgbaImage::new(width, height);
            let x = (width - glyph.width()) / 2;
            let y = (height - glyph.height()) / 2;
            image::imageops::replace(&mut pixels, &glyph, i64::from(x), i64::from(y));
            Some(Arc::new(TranscriptImage {
                protocol: ImageProtocol::Kitty,
                survives_history_insertion: false,
                columns: key.columns,
                rows: 2,
                pixels,
                cell_width,
                cell_height,
            }))
        });
        if self.cache.len() == CACHE_SIZE {
            self.cache.pop_front();
        }
        self.cache.push_back((key, image.clone()));
        image
    }

    pub(super) fn paint(
        &mut self,
        cell: &dyn HistoryCell,
        row: Rect,
        bottom: u16,
        buf: &Buffer,
    ) -> bool {
        let Some(emoji) = cell
            .as_any()
            .downcast_ref::<UserHistoryCell>()
            .and_then(UserHistoryCell::reaction_emoji)
        else {
            return false;
        };
        if !crate::terminal_capabilities::images::supports_reaction_overlay() {
            return false;
        }
        let Some(cell_size) = crate::tui::image_cells::terminal_cell_size() else {
            return false;
        };
        self.place(emoji, row, bottom, cell_size, buf)
    }

    fn place(
        &mut self,
        emoji: &'static str,
        row: Rect,
        bottom: u16,
        cell_size: (u32, u32),
        buf: &Buffer,
    ) -> bool {
        if row.y + 1 >= bottom {
            return false;
        }
        let columns = Span::raw(emoji).width() as u16;
        let Some(indent) = row.width.checked_sub(columns + 3).map(|indent| indent + 1) else {
            return false;
        };
        let area = Rect::new(row.x + indent, row.y, columns, 2);
        let prompt_bg = buf[(area.x, area.y)].bg;
        if prompt_bg == ratatui::style::Color::Reset
            || (area.x..area.right()).any(|x| {
                let below = &buf[(x, area.y + 1)];
                below.bg == prompt_bg || below.symbol() != " "
            })
        {
            return false;
        }
        let key = Key {
            emoji,
            columns,
            cell_size,
        };
        let Some(image) = self.image(key) else {
            return false;
        };
        self.placements.push(ImagePlacement {
            image,
            area,
            first_row: 0,
            file: None,
            terminal_id: None,
        });
        true
    }
}

#[cfg(test)]
mod tests;
