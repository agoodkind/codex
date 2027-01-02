//! [ag] Keep inline controls in terminal cells at the corners of the preview.
use super::Corners;
use super::TranscriptImage;
use crate::custom_terminal::Frame;
use crate::transcript_image::ImagePlacement;
use image::Rgba;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::sync::Weak;

#[derive(Default)]
pub(crate) struct Overlay {
    highlight: Option<(Weak<TranscriptImage>, Arc<TranscriptImage>)>,
    source: Weak<TranscriptImage>,
    corners: Option<Corners>,
    strips: Vec<ImagePlacement>,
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

    pub(crate) fn show(&mut self, frame: &mut Frame<'_>, index: usize, corners: Corners) {
        let original = frame.image_placements.remove(index);
        let image = &original.image;
        let area = Rect::new(0, 0, image.columns, image.rows);
        let source = Arc::downgrade(image);
        if !self.source.ptr_eq(&source) || self.corners != Some(corners) {
            self.source = source;
            self.corners = Some(corners);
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
        for (rect, label, _) in corners.buttons(area) {
            if visible.intersects(rect) {
                let button = translate(rect);
                frame.buffer.set_string(
                    button.x,
                    button.y,
                    label,
                    crate::style::footer_hint_label_style(),
                );
            }
        }
        let mut pieces = Vec::new();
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
