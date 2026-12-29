//! [ag] Use the image bounds for both pointer targets and SVG placement.
use super::Action;
use super::TranscriptImage;
use super::icons;
use crate::transcript_image::ImagePlacement;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::sync::Weak;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corners {
    Hidden,
    Draft,
    Preview,
    Lightbox,
    DraftLightbox,
}

impl Corners {
    pub(crate) fn buttons(self, area: Rect) -> impl Iterator<Item = (Rect, Action)> {
        let draft = self == Self::Draft;
        let lightbox = matches!(self, Self::Lightbox | Self::DraftLightbox);
        let expand = matches!(self, Self::Preview | Self::Draft);
        let visible = self != Self::Hidden && !area.is_empty();
        let height = if area.height >= 6 && area.width >= 10 {
            2
        } else {
            1
        };
        let width = (height * 2).min(area.width);
        let top = Rect::new(area.right() - width, area.y, width, height);
        let bottom = Rect {
            y: area.bottom().saturating_sub(height),
            ..top
        };
        let left = Rect { x: area.x, ..top };
        // Very wide or tall images may have only one row or column of cells.
        let remove = if area.width >= 2 * width {
            left
        } else {
            Rect {
                y: area.y.saturating_add(height),
                ..left
            }
        };
        let fullscreen = if area.height >= 2 * height {
            bottom
        } else {
            Rect {
                x: top.x.saturating_sub(width),
                ..top
            }
        };
        [
            (visible && draft && remove.bottom() <= area.bottom())
                .then_some((remove, Action::Remove)),
            (visible && lightbox && !left.intersects(top)).then_some((left, Action::Toggle)),
            (visible && self == Self::DraftLightbox && !bottom.intersects(top)).then_some((
                Rect {
                    x: area.x,
                    ..bottom
                },
                Action::Remove,
            )),
            visible.then_some((top, Action::External)),
            (visible
                && expand
                && area.contains(fullscreen.as_position())
                && !top.intersects(fullscreen)
                && (!draft || !remove.intersects(fullscreen)))
            .then_some((fullscreen, Action::Fullscreen)),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn targets(self, area: Rect) -> impl Iterator<Item = (Rect, Action)> {
        self.buttons(area).chain([(area, Action::Toggle)])
    }
}

#[derive(Default)]
pub(crate) struct Overlay {
    cached: Option<(Weak<TranscriptImage>, Corners, Arc<TranscriptImage>)>,
}

impl Overlay {
    pub(crate) fn show(
        &mut self,
        original: &Arc<TranscriptImage>,
        corners: Corners,
    ) -> Arc<TranscriptImage> {
        let source = Arc::downgrade(original);
        if let Some((key, kind, image)) = &self.cached
            && *kind == corners
            && key.ptr_eq(&source)
        {
            return Arc::clone(image);
        }
        let mut image = original.as_ref().clone();
        corners.draw(&mut image);
        let image = Arc::new(image);
        self.cached = Some((source, corners, Arc::clone(&image)));
        image
    }
}

impl Corners {
    // Large viewports can have unused black margins outside the bounded image.
    pub(crate) fn lightbox(
        self,
        mut image: Arc<TranscriptImage>,
        viewport: Rect,
    ) -> (Rect, Vec<ImagePlacement>) {
        let area = image.centered_in(viewport);
        let placement = |image, area| ImagePlacement {
            image,
            area,
            first_row: 0,
            file: None,
            terminal_id: None,
        };
        if self
            .buttons(viewport)
            .any(|(button, _)| button.intersects(area))
        {
            self.draw(Arc::make_mut(&mut image));
            return (area, vec![placement(image, area)]);
        }
        let mut placements = Vec::new();
        for (button, action) in self.buttons(viewport) {
            let width = image.cell_width.saturating_mul(u32::from(button.width));
            let height = image.cell_height.saturating_mul(u32::from(button.height));
            // Bound the allocation even if a terminal reports invalid cell metrics.
            if width.max(height) > crate::image_decode::MAX_PREVIEW_EDGE {
                self.draw(Arc::make_mut(&mut image));
                return (area, vec![placement(image, area)]);
            }
            let mut pixels =
                image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
            icons::paint(
                &mut pixels,
                Rect::new(0, 0, width as u16, height as u16),
                action,
                self == Self::DraftLightbox,
            );
            let icon = TranscriptImage {
                columns: button.width,
                rows: button.height,
                pixels,
                ..*image
            };
            placements.push(placement(Arc::new(icon), button));
        }
        placements.push(placement(image, area));
        (viewport, placements)
    }

    fn draw(self, image: &mut TranscriptImage) {
        let area = Rect::new(0, 0, image.columns, image.rows);
        let (width, height) = image.pixels.dimensions();
        let x = |col: u16| (u32::from(col) * width / u32::from(area.width)) as u16;
        let y = |row: u16| (u32::from(row) * height / u32::from(area.height)) as u16;
        // Fractional terminal cells outside the border are transparent.
        let left = (0..width)
            .find(|&x| image.pixels[(x, height / 2)][3] != 0)
            .unwrap_or(0);
        let top = (0..height)
            .find(|&y| image.pixels[(width / 2, y)][3] != 0)
            .unwrap_or(0);
        let content = Rect::new(
            left as u16,
            top as u16,
            (width - 2 * left) as u16,
            (height - 2 * top) as u16,
        );
        for (rect, action) in self.buttons(area) {
            let bounds = Rect::new(
                x(rect.x),
                y(rect.y),
                x(rect.right()) - x(rect.x),
                y(rect.bottom()) - y(rect.y),
            );
            icons::paint(
                &mut image.pixels,
                bounds.intersection(content),
                action,
                self == Corners::DraftLightbox,
            );
        }
    }
}
