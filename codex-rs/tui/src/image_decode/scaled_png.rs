//! [ag] Reduce PNG scanlines directly into a small, alpha-weighted image.
use super::MAX_PREVIEW_EDGE;
use super::Preview;
use image::DynamicImage;
use image::Limits;
use image::Rgba;
use image::RgbaImage;
use image::metadata::Orientation;
use std::io::Cursor;

// Adam7 visits each source pixel once, in seven passes with different strides.
const ADAM7: [(u32, u32, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

#[derive(Clone, Default)]
struct Bin {
    channels: [u64; 3],
    alpha: u64,
    count: u64,
}

impl Bin {
    fn add(&mut self, pixel: &[u8]) {
        let (rgb, alpha) = match pixel {
            [l] => ([*l; 3], 255),
            [l, a] => ([*l; 3], *a),
            [r, g, b] => ([*r, *g, *b], 255),
            [r, g, b, a] => ([*r, *g, *b], *a),
            _ => return,
        };
        for (sum, value) in self.channels.iter_mut().zip(rgb) {
            *sum += u64::from(value) * u64::from(alpha);
        }
        self.alpha += u64::from(alpha);
        self.count += 1;
    }

    fn pixel(&self) -> Rgba<u8> {
        let [r, g, b] = self
            .channels
            .map(|sum| ((sum + self.alpha / 2) / self.alpha.max(1)) as u8);
        Rgba([
            r,
            g,
            b,
            ((self.alpha + self.count / 2) / self.count.max(1)) as u8,
        ])
    }
}

pub(super) fn decode(bytes: &[u8], mut limits: Limits) -> Option<Preview> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: usize::try_from(limits.max_alloc?).ok()?,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let info = decoder.read_header_info().ok()?;
    let (width, height) = info.size();
    // Bound work independently of the compressed file size.
    if u64::from(width) * u64::from(height) > 128 * 1024 * 1024 {
        return None;
    }
    let edge = width.max(height);
    let scale = |n: u32| {
        ((u64::from(n) * u64::from(MAX_PREVIEW_EDGE) + u64::from(edge / 2)) / u64::from(edge))
            .max(1) as u32
    };
    let (w, h) = (scale(width), scale(height));
    let count = (w * h) as usize;
    limits.reserve_usize(count * (size_of::<Bin>() + 4)).ok()?;
    // Reserve space for raw scanlines, the expanded row and decoder metadata.
    limits.reserve(u64::from(width) * 32).ok()?;
    decoder.set_limits(png::Limits {
        bytes: usize::try_from(limits.max_alloc?).ok()?,
    });
    let mut reader = decoder.read_info().ok()?;
    let channels = reader.output_color_type().0.samples();
    let passes: &[_] = if reader.info().interlaced {
        &ADAM7
    } else {
        &[(0, 0, 1, 1)]
    };
    let mut bins = vec![Bin::default(); count];
    for &(left, top, dx, dy) in passes {
        if left >= width {
            continue;
        }
        for y in (top..height).step_by(dy) {
            let row = reader.next_row().ok()??;
            let dest_y = u64::from(y) * u64::from(h) / u64::from(height);
            let pixels = row.data().chunks_exact(channels);
            let columns = (left..width).step_by(dx);
            if pixels.len() != columns.len() {
                return None;
            }
            for (x, pixel) in columns.zip(pixels) {
                let dest_x = u64::from(x) * u64::from(w) / u64::from(width);
                bins[(dest_y * u64::from(w) + dest_x) as usize].add(pixel);
            }
        }
    }
    if reader.next_row().ok()?.is_some() {
        return None;
    }
    reader.finish().ok()?;
    let pixels = RgbaImage::from_fn(w, h, |x, y| bins[(y * w + x) as usize].pixel());
    drop(bins);
    let mut image = DynamicImage::ImageRgba8(pixels);
    let mut size = (width, height);
    if let Some(orientation) = reader
        .info()
        .exif_metadata
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
    {
        image.apply_orientation(orientation);
        if orientation.to_exif() >= 5 {
            size = (height, width);
        }
    }
    Some(Preview { image, size })
}

#[cfg(test)]
mod tests;
