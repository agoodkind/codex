//! The draft thumbnail strip keeps only visible rasters between draws and places them
//! in textarea reference order. Attachment numbering and submission order are independent.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::attachments::Action;
use super::attachments::Attachment;
use super::attachments::Corners;
use super::attachments::Hit;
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
        self.draft
            .layout(width, available, images.iter())
            .fit_terminal(self.style.protocol, Some(self.style.cell_size))
            .height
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
            .layout(area.width, area.height, ordered.iter().copied())
            .fit_terminal(self.style.protocol, Some(self.style.cell_size));
        let corners = if self.draft.interactive {
            Corners::Draft
        } else {
            Corners::Hidden
        };
        let inner = corners.image_area(layout.tile(area, layout.start));
        let extent = (inner.width, inner.height);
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
        let size = current.tile_size();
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
                let size = size?;
                let style = current;
                loading.start(&self.frames, async { true }, move || {
                    let tile = file
                        .read_attachment()
                        .map(|preview| Arc::new(style.make_tile(&preview, size)));
                    (file, style, tile)
                });
                None
            });
            let mut tile = Rect::new(x, area.y, layout.columns, layout.rows);
            if let Some(image) = image {
                let source = Attachment::Draft(Arc::new(attachment.clone()));
                let hover = layout.hover_area(tile);
                hits.push(Hit {
                    owner: None,
                    hover,
                    label: "",
                    area: corners.image_area(tile),
                    attachment: source.clone(),
                    action: Action::Toggle,
                });
                for (rect, text, action) in corners.buttons(tile).chain(layout.controls(area)) {
                    hits.push(Hit {
                        hover,
                        label: text,
                        owner: None,
                        area: rect,
                        attachment: source.clone(),
                        action,
                    });
                }
                placements.push(ImagePlacement {
                    image,
                    area: corners.image_area(tile),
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
        if !placements.is_empty() {
            for ((column, label), tile, attachment) in missing {
                if let Some((button, glyph, action)) = corners
                    .buttons(tile)
                    .find(|(_, _, action)| *action == Action::Remove)
                {
                    hits.push(Hit {
                        hover: tile,
                        label: glyph,
                        owner: None,
                        area: button,
                        action,
                        attachment: Attachment::Draft(Arc::new(attachment.clone())),
                    });
                }
                buf.set_string(column, area.y + layout.rows / 2, label, style);
            }
        }
        if layout.hidden > 0 {
            buf.set_string(x, area.y, format!("+{}", layout.hidden), style);
        }
    }
}

impl TileStyle {
    fn tile_size(&self) -> Option<(u32, u32)> {
        let (cell_width, cell_height) = self.cell_size;
        let width = u32::from(self.extent.0).checked_mul(cell_width)?;
        let height = u32::from(self.extent.1).checked_mul(cell_height)?;
        let scale = width
            .max(height)
            .div_ceil(crate::image_decode::MAX_PREVIEW_EDGE)
            .max(1);
        // Kitty scales the raster to the tile. Sixel must paint at the physical cell size.
        if scale > 1 && self.protocol == ImageProtocol::Sixel {
            return None;
        }
        Some(((width / scale).max(3), (height / scale).max(3)))
    }

    fn make_tile(&self, preview: &Preview, (width, height): (u32, u32)) -> TranscriptImage {
        let (cell_width, cell_height) = self.cell_size;
        let pixels = preview.thumbnail(width - 2, height - 2).into_rgba8();
        let (r, g, b) = self.background;
        let contrast = if crate::color::is_light(self.background) {
            0
        } else {
            255
        };
        let (red, green, blue) = crate::color::blend(
            (contrast, contrast, contrast),
            self.background,
            /*alpha*/ 0.45,
        );
        let edge = Rgba([red, green, blue, 255]);
        let mut tile = RgbaImage::from_fn(width, height, |x, y| {
            if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
                edge
            } else {
                Rgba([r, g, b, 255])
            }
        });
        image::imageops::overlay(
            &mut tile,
            &pixels,
            i64::from((width - pixels.width()) / 2),
            i64::from((height - pixels.height()) / 2),
        );
        TranscriptImage {
            protocol: self.protocol,
            survives_history_insertion: self.protocol.survives_history_insertion(),
            columns: self.extent.0,
            rows: self.extent.1,
            pixels: tile,
            cell_width,
            cell_height,
        }
    }
}

impl TileStyle {
    pub(super) fn render(
        preview: &Preview,
        protocol: ImageProtocol,
        cell_size: (u32, u32),
        area: Rect,
    ) -> Option<Arc<TranscriptImage>> {
        let style = Self {
            protocol,
            cell_size,
            extent: (area.width, area.height),
            background: crate::terminal_palette::default_bg()
                .map(crate::style::user_message_bg_rgb)
                .unwrap_or((48, 48, 48)),
        };
        Some(Arc::new(style.make_tile(preview, style.tile_size()?)))
    }
}
