//! The draft thumbnail strip keeps only visible rasters between draws and places them
//! in textarea reference order. Attachment numbering and submission order are independent.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::attachments::Action;
use super::attachments::Attachment;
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
use codex_image_preview::DraftLayout;
use codex_image_preview::WIDTH;
const HEIGHT: u16 = 3;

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
    available: std::cell::Cell<u16>,
    frames: FrameRequester,
    loading: RefCell<ImageLoader<(ImageFile, TileStyle, Tile)>>,
    cache: RefCell<HashMap<(ImageFile, (u16, u16)), Tile>>,
    pub(crate) placements: RefCell<Vec<ImagePlacement>>,
    highlight: RefCell<Option<(std::sync::Weak<TranscriptImage>, Arc<TranscriptImage>)>>,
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
            available: Default::default(),
            loading: RefCell::default(),
            cache: RefCell::default(),
            placements: RefCell::default(),
            highlight: RefCell::default(),
        })
    }

    /// Reserve a blank row between any visible strip and the draft.
    pub(crate) fn height(
        &self,
        width: u16,
        available: u16,
        images: &[LocalImageAttachment],
    ) -> u16 {
        let budget = self.draft.image_budget(available);
        self.available.set(budget);
        let mut rows = codex_image_preview::PreviewRows::new(width);
        let cache = self.cache.borrow();
        let layouts = DraftLayout::new(width, budget, self.draft.preferred);
        for attachment in images {
            let layout = layouts.for_image(attachment, &self.draft.expanded);
            if layout.visible == 0 {
                continue;
            }
            let extent = (layout.columns, layout.rows);
            let tile = ImageFile::at(&attachment.path)
                .and_then(|file| cache.get(&(file, extent)).and_then(Option::as_deref));
            let (columns, height) = tile.map_or(extent, |image| (image.columns, image.rows));
            rows.place_preview(columns, height, self.draft.corners());
        }
        if rows.height() == 0 {
            return 0;
        }
        let hint = u16::from(self.draft.focus.is_some());
        // The composer measures again with the allocated height. A two-row raster
        // still needs the smallest thumbnail budget on that second measurement.
        rows.height()
            .max(HEIGHT)
            .saturating_add(1 + hint)
            .min(available)
    }

    pub(crate) fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        attachments: &[LocalImageAttachment],
        textarea: &TextArea,
    ) {
        let draft = &self.draft;
        let mut cache = self.cache.borrow_mut();
        let mut hits = draft.hits.borrow_mut();
        let mut tiles = draft.tiles.borrow_mut();
        let mut placements = self.placements.borrow_mut();
        let mut loading = self.loading.borrow_mut();
        hits.clear();
        tiles.clear();
        placements.clear();
        draft.viewport.set(Rect::default());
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
        if let Some((file, style, tile)) = loading.poll() {
            cache.insert((file, style.extent), tile);
            self.frames.schedule_frame();
        }
        let mut rows = codex_image_preview::PreviewRows::new(area.width);
        let mut valid_keys = std::collections::HashSet::new();
        let layouts = DraftLayout::new(area.width, self.available.get(), draft.preferred);
        let [thumbnail_extent, expanded_extent] = layouts.extents();
        let mut rendered = Vec::new();
        let mut row_tiles = Vec::new();
        for attachment in ordered {
            let layout = layouts.for_image(attachment, &draft.expanded);
            if layout.visible == 0 {
                continue;
            }
            let extent = (layout.columns, layout.rows);
            let style = TileStyle {
                extent,
                ..self.style
            };
            let file = ImageFile::at(&attachment.path);
            let mut failed = file.is_none();
            let image = file.and_then(|file| {
                let key = (file.clone(), extent);
                valid_keys.insert((file.clone(), thumbnail_extent));
                valid_keys.insert((file.clone(), expanded_extent));
                if let Some(tile) = cache.get(&key) {
                    failed = tile.is_none();
                    return tile.clone();
                }
                loading.start(&self.frames, async { true }, move || {
                    let tile = file
                        .read_attachment()
                        .and_then(|preview| style.make_tile(&preview, Surface::Inline));
                    (file, style, tile)
                });
                None
            });
            let (columns, height) = image
                .as_ref()
                .map_or(extent, |image| (image.columns, image.rows));
            let tile = rows.place_preview(columns, height, self.draft.corners());
            let attachment = Attachment::Draft(Arc::new(attachment.clone()));
            tiles.push(Hit {
                hover: tile,
                area: tile,
                owner: None,
                attachment,
                action: Action::Toggle,
            });
            row_tiles.push((tile, layout.expanded));
            rendered.push((image, failed));
        }
        cache.retain(|key, _| valid_keys.contains(key));
        let hint = u16::from(draft.focus.is_some() && area.height > 2);
        let viewport = Rect {
            height: area.height.saturating_sub(1),
            ..area
        };
        draft.viewport.set(viewport);
        draft.content_height.set(rows.height());
        let offset = if draft.reveal_focus {
            tiles
                .iter()
                .find(|hit| draft.focus.as_ref() == Some(&hit.attachment))
                .map_or(draft.scroll.get(), |hit| {
                    draft
                        .scroll
                        .get()
                        .min(hit.area.y)
                        .max(hit.area.bottom().saturating_sub(viewport.height))
                })
        } else {
            draft.scroll.get()
        };
        draft.scroll_to(offset);
        let scroll = draft.scroll.get();
        let visible = Rect::new(0, scroll, viewport.width, viewport.height);
        let clip = |rect: Rect| {
            let rect = rect.intersection(visible);
            (!rect.is_empty()).then(|| {
                Rect::new(
                    viewport.x + rect.x,
                    viewport.y + rect.y - scroll,
                    rect.width,
                    rect.height,
                )
            })
        };
        let has_image = rendered.iter().any(|(image, _)| image.is_some());
        for (hit, (image, failed)) in tiles.iter().zip(rendered) {
            let Some(area) = clip(hit.area) else {
                continue;
            };
            if let Some(image) = image {
                for (rect, action) in draft.corners().targets(hit.area) {
                    if let Some(rect) = clip(rect) {
                        hits.push(Hit {
                            area: rect,
                            hover: area,
                            action,
                            ..hit.clone()
                        });
                    }
                }
                let image = if draft.focus.as_ref() == Some(&hit.attachment) {
                    self.highlighted(&image)
                } else {
                    image
                };
                placements.push(ImagePlacement {
                    image,
                    area,
                    first_row: usize::from(scroll.saturating_sub(hit.area.y)),
                    file: None,
                    terminal_id: None,
                });
            } else if failed
                && has_image
                && let Attachment::Draft(image) = &hit.attachment
            {
                let mut x = area.x;
                if draft.interactive {
                    let button = Rect::new(x, area.y, 1, 1);
                    hits.push(Hit {
                        area: button,
                        hover: area,
                        action: Action::Remove,
                        ..hit.clone()
                    });
                    x += 1;
                }
                let room = usize::from(area.right() - x);
                let short;
                let label = if image.placeholder.len() > room {
                    short = image.placeholder.replace("Image ", "");
                    &short
                } else {
                    &image.placeholder
                };
                buf.set_stringn(
                    x,
                    area.y + area.height / 2,
                    label,
                    room,
                    crate::style::secondary_text_style(),
                );
            }
        }
        if draft.interactive {
            for (slot, rect) in codex_image_preview::collapse_targets(&row_tiles, area.width) {
                if let Some(rect) = clip(rect) {
                    let hit = &tiles[slot];
                    hits.push(Hit {
                        area: rect,
                        hover: clip(hit.area).unwrap_or_default(),
                        action: Action::CollapseRow,
                        ..hit.clone()
                    });
                }
            }
        }
        if hint != 0
            && let Some(focus) = &draft.focus
        {
            let label = if draft.expanded.contains(focus) {
                "Enter Full screen   O Open externally   Del Remove   Esc Shrink"
            } else {
                "Enter Enlarge   O Open externally   Del Remove   Esc Back"
            };
            buf.set_stringn(
                area.x,
                viewport.bottom(),
                label,
                usize::from(area.width),
                crate::style::secondary_text_style(),
            );
        }
    }

    fn highlighted(&self, image: &Arc<TranscriptImage>) -> Arc<TranscriptImage> {
        let mut cache = self.highlight.borrow_mut();
        let source = Arc::downgrade(image);
        if let Some((old, marked)) = &*cache
            && old.ptr_eq(&source)
        {
            return Arc::clone(marked);
        }
        let mut marked = image.as_ref().clone();
        let (width, height) = marked.pixels.dimensions();
        let accent = Rgba([62, 181, 255, 255]);
        for inset in 0..2.min(width / 2).min(height / 2) {
            for x in inset..width - inset {
                marked.pixels.put_pixel(x, inset, accent);
                marked.pixels.put_pixel(x, height - inset - 1, accent);
            }
            for y in inset..height - inset {
                marked.pixels.put_pixel(inset, y, accent);
                marked.pixels.put_pixel(width - inset - 1, y, accent);
            }
        }
        let marked = Arc::new(marked);
        *cache = Some((source, Arc::clone(&marked)));
        marked
    }
}

impl TileStyle {
    fn make_tile(mut self, preview: &Preview, surface: Surface) -> Tile {
        let mut size = codex_image_preview::Tile {
            extent: self.extent,
            cell_size: self.cell_size,
            sixel: self.protocol == ImageProtocol::Sixel,
        };
        let (width, height) = size.fit_tile(preview.size, surface)?;
        self.extent = size.extent;
        let (cell_width, cell_height) = self.cell_size;
        let (w, h) = codex_image_preview::Tile::content_size(preview.size, width, height);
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
