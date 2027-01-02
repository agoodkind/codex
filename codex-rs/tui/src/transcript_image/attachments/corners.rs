//! [ag] Draw icon buttons for inline and full-screen images.
use super::Action;
use super::Corners;
use super::TranscriptImage;
use crate::custom_terminal::Frame;
use crate::pets::ImageProtocol;
use crate::transcript_image::ImagePlacement;
use codex_image_preview::ICON_COLUMNS;
use image::Rgba;
use image::RgbaImage;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::sync::Arc;
use std::sync::Weak;

struct CornerIcon {
    action: Action,
    selected: bool,
    background: (u8, u8, u8),
    image: Arc<TranscriptImage>,
}

#[derive(Default)]
pub(crate) struct Overlay {
    highlight: Option<(Weak<TranscriptImage>, Arc<TranscriptImage>)>,
    source: Weak<TranscriptImage>,
    corners: Option<Corners>,
    strips: Vec<ImagePlacement>,
    icons: Vec<CornerIcon>,
}

impl Overlay {
    pub(crate) fn highlighted(&mut self, image: &Arc<TranscriptImage>) -> Arc<TranscriptImage> {
        let cache = &mut self.highlight;
        let source = Arc::downgrade(image);
        if let Some((old, marked)) = cache.as_ref()
            && old.ptr_eq(&source)
        {
            return Arc::clone(marked);
        }
        let mut marked = image.as_ref().clone();
        let (width, height) = marked.pixels.dimensions();
        let accent = Rgba([62, 181, 255, 255]);
        for inset in 0..3.min(width / 2).min(height / 2) {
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

    pub(crate) fn show(
        &mut self,
        frame: &mut Frame<'_>,
        index: usize,
        corners: Corners,
        active: Option<Rect>,
    ) {
        let original = frame.image_placements.remove(index);
        let image = &original.image;
        let area = Rect::new(0, 0, image.columns, image.rows);
        let source = Arc::downgrade(image);
        if !self.source.ptr_eq(&source) || self.corners != Some(corners) {
            self.source = source;
            self.corners = Some(corners);
            self.icons.clear();
            self.prepare(image, area, corners);
        }

        // A scrolled transcript may show only part of the preview.
        let visible = Rect::new(
            0,
            original.first_row as u16,
            area.width,
            original.area.height,
        );
        let translate = |rect: Rect| {
            Rect::new(
                original.area.x + rect.x,
                original.area.y + (rect.y - visible.y),
                rect.width,
                rect.height,
            )
        };
        let mut pieces = Vec::new();
        for (rect, label, action) in corners.buttons(area) {
            if !visible.intersects(rect) {
                continue;
            }
            let button = translate(rect);
            let (x, label_x) = if action == Action::Widen {
                (button.x, button.x + ICON_COLUMNS)
            } else {
                (button.right() - ICON_COLUMNS, button.x)
            };
            let background = match frame.buffer[(x, button.y)].bg {
                Color::Rgb(r, g, b) => (r, g, b),
                _ => crate::terminal_palette::default_bg().unwrap_or((48, 48, 48)),
            };
            if !label.is_empty() {
                frame.buffer.set_string(
                    label_x,
                    button.y,
                    label,
                    crate::style::footer_hint_label_style(),
                );
            }
            pieces.push(ImagePlacement {
                area: Rect::new(x, button.y, ICON_COLUMNS, 1),
                image: self.icon(
                    image.protocol,
                    (image.cell_width, image.cell_height),
                    action,
                    active == Some(button),
                    background,
                ),
                first_row: 0,
                file: None,
                terminal_id: None,
            });
        }
        for strip in &self.strips {
            let clip = strip.area.intersection(visible);
            if !clip.is_empty() {
                let mut placement = strip.registration();
                placement.area = translate(clip);
                placement.first_row += usize::from(clip.y - strip.area.y);
                pieces.push(placement);
            }
        }
        frame.image_placements.splice(index..index, pieces);
    }

    pub(crate) fn icon(
        &mut self,
        protocol: ImageProtocol,
        (cell_width, cell_height): (u32, u32),
        action: Action,
        selected: bool,
        bg: (u8, u8, u8),
    ) -> Arc<TranscriptImage> {
        if let Some(cached) = self.icons.iter().find(|icon| {
            icon.image.protocol == protocol
                && icon.image.cell_width == cell_width
                && icon.image.cell_height == cell_height
                && icon.action == action
                && icon.selected == selected
                && icon.background == bg
        }) {
            return Arc::clone(&cached.image);
        }
        let width = cell_width * u32::from(ICON_COLUMNS);
        let height = cell_height;
        let light = crate::color::is_light(bg);
        let ink = match (selected, light) {
            (true, false) => [62, 181, 255],
            (true, true) => [0, 100, 175],
            (false, true) => [64, 64, 68],
            (false, false) => [197, 197, 202],
        };
        let pixels = icon_pixels(action, width, height, [bg.0, bg.1, bg.2], ink);
        let icon = Arc::new(TranscriptImage {
            columns: ICON_COLUMNS,
            rows: 1,
            pixels,
            protocol,
            survives_history_insertion: protocol.survives_history_insertion(),
            cell_width,
            cell_height,
        });
        // Cache at most the resting and highlighted forms of each corner.
        if self.icons.len() >= 6 {
            self.icons.clear();
        }
        self.icons.push(CornerIcon {
            action,
            selected,
            background: bg,
            image: Arc::clone(&icon),
        });
        icon
    }

    // Kitty placeholders and Sixel pixels can cover text. Only crop the two
    // rows with controls. The terminal can draw the middle from the source.
    fn prepare(&mut self, image: &Arc<TranscriptImage>, area: Rect, corners: Corners) {
        self.strips.clear();
        let (top, bottom) = corners.strips(area);
        self.push_row(image, top);
        if area.height > 2 {
            self.strips.push(ImagePlacement {
                image: Arc::clone(image),
                area: Rect::new(0, 1, area.width, area.height - 2),
                first_row: 1,
                file: None,
                terminal_id: None,
            });
        }
        if area.height > 1 {
            self.push_row(image, bottom);
        }
    }

    fn push_row(&mut self, image: &TranscriptImage, row: Rect) {
        if row.is_empty() {
            return;
        }
        let (width, height) = image.pixels.dimensions();
        let x = |col: u16| u32::from(col) * width / u32::from(image.columns);
        let y = |line: u16| u32::from(line) * height / u32::from(image.rows);
        let pixels = image::imageops::crop_imm(
            &image.pixels,
            x(row.x),
            y(row.y),
            x(row.right()) - x(row.x),
            y(row.bottom()) - y(row.y),
        )
        .to_image();
        self.strips.push(ImagePlacement {
            image: Arc::new(TranscriptImage {
                columns: row.width,
                rows: 1,
                pixels,
                ..*image
            }),
            area: row,
            first_row: 0,
            file: None,
            terminal_id: None,
        });
    }
}

// Draw in a centered 24-unit square. Sample each pixel on a 4 by 4 grid
// so small diagonals keep their weight across terminal fonts and densities.
fn icon_pixels(action: Action, width: u32, height: u32, bg: [u8; 3], ink: [u8; 3]) -> RgbaImage {
    let scale = 24.0 / width.min(height).max(1) as f32;
    let inside = |x: f32, y: f32| {
        let signed_x = x;
        let x = x.abs();
        let y = y.abs();
        match action {
            Action::Remove => (x - y).abs() <= 1.5 && x + y <= 8.4,
            Action::Fullscreen => x.max(y) <= 9.25 && x.max(y) >= 7.0 && x.min(y) >= 2.5,
            Action::Widen => {
                (0.875..=10.5).contains(&x) && y <= 1.125
                    || (x + y - 10.5).abs() <= 1.6 && x - y >= 3.0 && x <= 11.5
            }
            Action::Toggle | Action::External => {
                let tip = if action == Action::Toggle {
                    -signed_x
                } else {
                    signed_x
                };
                x <= 9.0 && y <= 1.125 || (tip + y - 9.0).abs() <= 1.6 && tip >= 1.5 && tip <= 10.0
            }
            Action::CollapseRow => unreachable!("collapsing a row has no button"),
        }
    };
    RgbaImage::from_fn(width, height, |px, py| {
        let mut count = 0u16;
        for sy in 0..4 {
            for sx in 0..4 {
                let x = (px as f32 + (sx as f32 + 0.5) / 4.0 - width as f32 / 2.0) * scale;
                let y = (py as f32 + (sy as f32 + 0.5) / 4.0 - height as f32 / 2.0) * scale;
                count += u16::from(inside(x, y));
            }
        }
        if count == 0 {
            return Rgba([0; 4]);
        }
        let channel = |index: usize| {
            ((u16::from(bg[index]) * (16 - count) + u16::from(ink[index]) * count + 8) / 16) as u8
        };
        Rgba([channel(0), channel(1), channel(2), 255])
    })
}
