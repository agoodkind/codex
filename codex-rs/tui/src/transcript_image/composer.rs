//! The draft thumbnail strip keeps only visible rasters between draws and places them
//! in textarea reference order. Attachment numbering and submission order are independent.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::attachments::Action;
use super::attachments::Attachment;
use super::attachments::Corners;
use super::attachments::Hit;
use super::attachments::Surface;
use image::Rgba;
use image::RgbaImage;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::ImagePlacement;
use super::TranscriptImage;
use super::background::ImageLoader;
use super::local::ImageFile;
use crate::bottom_pane::LocalImageAttachment;
use crate::bottom_pane::TextArea;
use crate::image_decode::Preview;
use crate::pets::ImageProtocol;
use crate::tui::FrameRequester;

// Six columns by three rows is square with typical 8 × 16 pixel cells.
const WIDTH: u16 = 6;
const HEIGHT: u16 = 3;
const MAX_ATTACHMENT_PIXELS: u32 = 8_000_000;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct TileStyle {
    extent: (u16, u16),
    protocol: ImageProtocol,
    cell_size: (u32, u32),
    background: (u8, u8, u8),
}

type Tile = Option<Arc<TranscriptImage>>;

pub(crate) struct ComposerImages {
    style: TileStyle,
    pub(crate) draft: super::attachments::Draft,
    extent: std::cell::Cell<(u16, u16)>,
    available: std::cell::Cell<u16>,
    frames: FrameRequester,
    loading: RefCell<ImageLoader<(ImageFile, TileStyle, Tile)>>,
    cache: RefCell<HashMap<ImageFile, Tile>>,
    pub(crate) placements: RefCell<Vec<ImagePlacement>>,
}

impl ComposerImages {
    pub(crate) fn for_terminal(
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
        previous: Option<Self>,
        frames: &FrameRequester,
    ) -> Option<Self> {
        // Kitty can scale a nominal raster into its cell placement. Sixel needs physical pixels.
        let cell_size =
            cell_size.or_else(|| (protocol != ImageProtocol::Sixel).then_some((8, 16)))?;
        let background = crate::terminal_palette::default_bg()
            .map(crate::style::user_message_bg_rgb)
            .unwrap_or((48, 48, 48));
        let style = TileStyle {
            extent: (WIDTH, HEIGHT),
            protocol,
            cell_size,
            background,
        };
        if previous.as_ref().is_some_and(|old| old.style == style) {
            return previous;
        }
        Some(Self {
            style,
            frames: frames.clone(),
            draft: Default::default(),
            extent: Default::default(),
            available: Default::default(),
            loading: previous.map(|old| old.loading).unwrap_or_default(),
            cache: RefCell::default(),
            placements: RefCell::default(),
        })
    }

    /// Reserve a blank row between any visible strip and the draft.
    pub(crate) fn height(
        &self,
        width: u16,
        available: u16,
        images: &[LocalImageAttachment],
    ) -> u16 {
        let layout = self.draft.layout(width, available, images.iter());
        self.available.set(available);
        if self.extent.get() == (layout.columns, layout.rows) && !self.loading.borrow().is_loading()
        {
            let cache = self.cache.borrow();
            if let Some(rows) = cache.values().flatten().map(|image| image.rows).max() {
                return layout.height.min(rows + 1);
            }
        }
        layout.height
    }

    pub(crate) fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        attachments: &[LocalImageAttachment],
        textarea: &TextArea,
    ) {
        let mut cache = self.cache.borrow_mut();
        let mut hits = self.draft.hits.borrow_mut();
        hits.clear();
        let mut loading = self.loading.borrow_mut();

        let mut placements = self.placements.borrow_mut();
        placements.clear();
        let style = crate::style::secondary_text_style();
        let mut x = area.x;
        if area.is_empty() {
            return;
        }
        let mut ordered: Vec<_> = attachments.iter().collect();
        if ordered.len() > 1 {
            let positions: HashMap<_, _> = textarea
                .text_element_ranges()
                .map(|range| (&textarea.text()[range.clone()], range.start))
                .collect();
            ordered.sort_by_key(|image| {
                positions
                    .get(image.placeholder.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        let layout = self
            .draft
            .layout(area.width, self.available.get(), ordered.iter().copied());
        let corners = if self.draft.interactive {
            Corners::Draft
        } else {
            Corners::Hidden
        };
        let extent = (layout.columns, layout.rows);
        let current = TileStyle {
            extent,
            ..self.style
        };
        let mut previous = std::mem::take(&mut *cache);
        if self.extent.replace(extent) != extent {
            previous.clear();
        }
        if let Some((file, loaded, tile)) = loading.poll()
            && loaded == current
        {
            previous.insert(file, tile);
        }
        let mut missing = Vec::new();
        for (slot, attachment) in ordered
            .into_iter()
            .skip(layout.start)
            .take(layout.visible)
            .enumerate()
        {
            let file = ImageFile::at(&attachment.path);
            let mut failed = file.is_none();
            let image = file.and_then(|file| {
                if let Some(tile) = previous.remove(&file) {
                    cache.insert(file.clone(), tile);
                }
                if let Some(tile) = cache.get(&file) {
                    failed = tile.is_none();
                    return tile.clone();
                }
                let style = current;
                loading.start(&self.frames, async { true }, move || {
                    let tile = file
                        .read_attachment()
                        .and_then(|preview| style.make_tile(&preview, Surface::Inline));
                    (file, style, tile)
                });
                None
            });
            let mut tile = Rect::new(x, area.y, layout.columns, layout.rows);
            if let Some(image) = image {
                let source = Attachment::Draft(Arc::new(attachment.clone()));
                tile.width = image.columns;
                tile.height = image.rows;
                if tile.bottom() > area.bottom() {
                    self.frames.schedule_frame();
                    return;
                }
                for (rect, action) in corners.targets(tile) {
                    hits.push(Hit {
                        hover: tile,
                        owner: None,
                        area: rect,
                        attachment: source.clone(),
                        action,
                    });
                }
                placements.push(ImagePlacement {
                    image,
                    area: tile,
                    first_row: 0,
                    file: None,
                    terminal_id: None,
                });
            } else if failed {
                let label = layout.missing_label(area, &mut tile, slot, &attachment.placeholder);
                missing.push((label, tile, attachment));
            }
            x = tile.right().saturating_add(1);
        }
        if let Some(rows) = placements.iter().map(|image| image.area.height).max()
            && rows + 1 != area.height
            && !loading.is_loading()
        {
            self.frames.schedule_frame();
        }
        if !placements.is_empty() {
            for ((column, label), tile, attachment) in missing {
                if corners == Corners::Draft && tile.width > 0 {
                    let button = Rect::new(tile.x, tile.y, 1, 1);
                    hits.push(Hit {
                        hover: tile,
                        owner: None,
                        area: button,
                        action: Action::Remove,
                        attachment: Attachment::Draft(Arc::new(attachment.clone())),
                    });
                }
                buf.set_string(
                    column,
                    area.y + area.height.min(layout.rows) / 2,
                    label,
                    style,
                );
            }
        }
        if layout.hidden > 0 {
            buf.set_string(x, area.y, format!("+{}", layout.hidden), style);
        }
    }
}

impl TileStyle {
    fn native_size(&self) -> Option<(u32, u32)> {
        let width = u32::from(self.extent.0).checked_mul(self.cell_size.0)?;
        let height = u32::from(self.extent.1).checked_mul(self.cell_size.1)?;
        (width >= 3 && height >= 3).then_some((width, height))
    }

    // Use the original dimensions even when the decoder sampled a large file.
    fn content_size((w, h): (u32, u32), width: u32, height: u32) -> (u32, u32) {
        let scale = (f64::from(width - 2) / f64::from(w))
            .min(f64::from(height - 2) / f64::from(h))
            .min(1.0);
        let fit = |axis: u32| ((f64::from(axis) * scale).round() as u32).max(1);
        (fit(w), fit(h))
    }

    fn fit_tile(&mut self, source: (u32, u32), surface: Surface) -> Option<(u32, u32)> {
        let (width, height) = self.native_size()?;
        let budget = u64::from(MAX_ATTACHMENT_PIXELS);
        if surface == Surface::Lightbox && u64::from(width) * u64::from(height) <= budget {
            return Some((width, height));
        }

        // Discard unused margins before sacrificing image detail.
        let (w, h) = Self::content_size(source, width, height);
        let cells = |pixels: u32, cell: u32| (pixels + 2).div_ceil(cell) as u16;
        let (cell_width, cell_height) = self.cell_size;
        let mut extent = (cells(w, cell_width), cells(h, cell_height));
        if surface == Surface::Inline {
            // Keep the controls usable even when the source is smaller than one cell.
            extent.0 = extent.0.max(WIDTH.min(self.extent.0));
            extent.1 = extent.1.max(2.min(self.extent.1));
        }
        self.extent = extent;
        let (width, height) = self.native_size()?;
        let count = u64::from(width) * u64::from(height);
        if count <= budget {
            return Some((width, height));
        }

        let ratio = (f64::from(MAX_ATTACHMENT_PIXELS) / count as f64).sqrt();
        let width = ((f64::from(width) * ratio) as u32).clamp(3, MAX_ATTACHMENT_PIXELS / 3);
        let height = ((f64::from(height) * ratio) as u32).clamp(3, MAX_ATTACHMENT_PIXELS / width);
        // Kitty scales a placement. Sixel needs an exact number of cells.
        if self.protocol == ImageProtocol::Sixel {
            self.extent = ((width / cell_width) as u16, (height / cell_height) as u16);
            return self.native_size();
        }
        Some((width, height))
    }

    fn make_tile(mut self, preview: &Preview, surface: Surface) -> Tile {
        let (width, height) = self.fit_tile(preview.size, surface)?;
        let (cell_width, cell_height) = self.cell_size;
        let (w, h) = Self::content_size(preview.size, width, height);
        let pixels = preview.image.thumbnail_exact(w, h).into_rgba8();
        let mut tile = if surface == Surface::Lightbox {
            RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]))
        } else {
            RgbaImage::new(width, height)
        };
        let left = (width - pixels.width()) / 2;
        let top = (height - pixels.height()) / 2;
        if surface == Surface::Inline {
            // Fill the control area for tiny originals without enlarging their pixels.
            let (r, g, b) = self.background;
            let contrast = if crate::color::is_light(self.background) {
                0
            } else {
                255
            };
            let (red, green, blue) =
                crate::color::blend((contrast, contrast, contrast), self.background, 0.45);
            let edge = Rgba([red, green, blue, 255]);
            let inset_x = if self.extent.0 <= WIDTH { 0 } else { left - 1 };
            let inset_y = if self.extent.1 <= 2 { 0 } else { top - 1 };
            let right = width - 1 - inset_x;
            let bottom = height - 1 - inset_y;
            for y in inset_y..=bottom {
                for x in inset_x..=right {
                    tile[(x, y)] = if x == inset_x || x == right || y == inset_y || y == bottom {
                        edge
                    } else {
                        Rgba([r, g, b, 255])
                    };
                }
            }
        }
        image::imageops::overlay(&mut tile, &pixels, i64::from(left), i64::from(top));
        Some(Arc::new(TranscriptImage {
            protocol: self.protocol,
            survives_history_insertion: self.protocol.survives_history_insertion(),
            columns: self.extent.0,
            rows: self.extent.1,
            pixels: tile,
            cell_width,
            cell_height,
        }))
    }
}

impl TileStyle {
    pub(super) fn render(
        preview: &Preview,
        protocol: ImageProtocol,
        cell_size: (u32, u32),
        area: Rect,
        surface: Surface,
    ) -> Option<Arc<TranscriptImage>> {
        let style = Self {
            protocol,
            cell_size,
            extent: (area.width, area.height),
            background: crate::terminal_palette::default_bg()
                .map(crate::style::user_message_bg_rgb)
                .unwrap_or((48, 48, 48)),
        };
        style.make_tile(preview, surface)
    }
}
