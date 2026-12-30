//! [ag] Keep inline controls in terminal cells at the corners of the preview.
use super::Action;
use super::TranscriptImage;
use crate::custom_terminal::Frame;
use crate::transcript_image::ImagePlacement;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::sync::Weak;
use unicode_width::UnicodeWidthStr;

// Request text presentation even when the terminal has an emoji font.
pub(crate) const TRASH: &str = "🗑\u{fe0e}";
pub(crate) const REMOVE: &str = "🗑\u{fe0e} Remove";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corners {
    Hidden,
    Draft,
    Preview,
}

impl Corners {
    fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, &'static str, Action)> {
        let visible = self != Self::Hidden && !area.is_empty();
        let draft = self == Self::Draft;
        let (remove, external, fullscreen) = if area.width >= 27 && area.height >= 4 {
            (REMOVE, "Open externally ↗\u{fe0e}", "Lightbox ⛶")
        } else {
            (TRASH, "↗\u{fe0e}", "⛶")
        };
        let left = Rect::new(area.x, area.y, remove.width() as u16, 1);
        let right = |y, label: &str| {
            let width = label.width() as u16;
            Rect::new(area.right().saturating_sub(width), y, width, 1)
        };
        let top = right(area.y, external);
        let bottom = right(area.bottom().saturating_sub(1), fullscreen);
        [
            (visible && draft && !left.intersects(top)).then_some((left, remove, Action::Remove)),
            visible.then_some((top, external, Action::External)),
            (visible && !bottom.intersects(top)).then_some((
                bottom,
                fullscreen,
                Action::Fullscreen,
            )),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn targets(self, area: Rect) -> impl Iterator<Item = (Rect, Action)> {
        self.buttons(area)
            .map(|(rect, _, action)| (rect, action))
            .chain([(area, Action::Toggle)])
    }
}

#[derive(Default)]
pub(crate) struct Overlay {
    source: Weak<TranscriptImage>,
    corners: Option<Corners>,
    strips: Vec<ImagePlacement>,
}

impl Overlay {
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
        for strip in &self.strips {
            let clip = strip.area.intersection(visible);
            if !clip.is_empty() {
                let mut placement = strip.registration();
                placement.area = translate(clip);
                placement.first_row += usize::from(clip.y - strip.area.y);
                frame.image_placements.push(placement);
            }
        }
    }

    // Kitty placeholders and Sixel pixels can cover text. Only crop the two
    // rows with controls. The terminal can draw the middle from the source.
    fn prepare(&mut self, image: &Arc<TranscriptImage>, area: Rect, corners: Corners) {
        self.strips.clear();
        let mut top = Rect { height: 1, ..area };
        let mut bottom = Rect {
            y: area.height - 1,
            ..top
        };
        for (rect, _, action) in corners.buttons(area) {
            match action {
                Action::Remove => {
                    top.x = rect.right();
                    top.width -= rect.width;
                }
                Action::External => top.width -= rect.width,
                Action::Fullscreen => bottom.width -= rect.width,
                Action::Toggle => {}
            }
        }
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
