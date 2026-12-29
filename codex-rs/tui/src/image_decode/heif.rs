//! [ag] Decode a HEIF primary image on the client that owns the attachment.

use super::MAX_PREVIEW_EDGE;
use super::Preview;
use image::DynamicImage;
use image::ImageBuffer;
use image::ImageResult;
use std::io;
use std::io::Read;
use std::io::Seek;
use std::path::Path;
use zune_heic::HeifDecoder;
use zune_heic::zune_core::bytestream::ZCursor;
use zune_heic::zune_core::colorspace::ColorSpace;
use zune_heic::zune_core::options::DecoderOptions;

const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
// A 48 megapixel camera image can include an alpha channel.
const MAX_PIXEL_BYTES: usize = 192 * 1024 * 1024;

pub(crate) fn has_extension(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["heic", "heiv", "heif"]
            .iter()
            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    })
}

pub(crate) fn has_header(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp")
        && matches!(
            bytes.get(8..12),
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1")
        )
}

pub(crate) fn check_file(file: &mut std::fs::File) -> io::Result<()> {
    if file.metadata()?.len() > MAX_FILE_BYTES as u64 {
        return Err(invalid("file exceeds 32 MiB"));
    }
    let mut header = [0; 12];
    file.read_exact(&mut header).map_err(invalid)?;
    file.rewind()?;
    if !has_header(&header) {
        return Err(invalid("missing HEIF file signature"));
    }
    Ok(())
}

pub(crate) fn preview_bytes(bytes: &[u8]) -> ImageResult<Preview> {
    if !has_header(bytes) {
        let format = image::guess_format(bytes)?;
        return match super::decode_preview(bytes, format) {
            Err(image::ImageError::Limits(error))
                if format == image::ImageFormat::Png
                    && error.kind() == image::error::LimitErrorKind::InsufficientMemory =>
            {
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(32 * 1024 * 1024);
                super::scaled_png::decode(bytes, limits).ok_or(image::ImageError::Limits(error))
            }
            result => result,
        };
    }
    let image = decode(bytes)?;
    let size = (image.width(), image.height());
    let image = if size.0.max(size.1) > MAX_PREVIEW_EDGE {
        image.thumbnail(MAX_PREVIEW_EDGE, MAX_PREVIEW_EDGE)
    } else {
        image
    };
    Ok(Preview { image, size })
}

pub(crate) fn read(reader: impl Read) -> io::Result<DynamicImage> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    decode(&bytes)
}

pub(crate) fn png_data_url(path: &Path) -> io::Result<String> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular file"));
    }
    let image = read(file)?;
    // A full camera frame can exceed the message budget even as a compressed PNG.
    let edge = codex_utils_image::MAX_DIMENSION;
    let image = if image.as_bytes().len() >= 24 * 1024 * 1024 {
        image.thumbnail(edge, edge)
    } else {
        image
    };
    let mut png = io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(io::Error::other)?;
    Ok(codex_utils_image::data_url_from_bytes(
        "image/png",
        png.get_ref(),
    ))
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Cannot decode HEIF image: {message}"),
    )
}

pub(crate) fn decode(bytes: &[u8]) -> io::Result<DynamicImage> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(invalid("file exceeds 32 MiB"));
    }
    if !has_header(bytes) {
        return Err(invalid("missing HEIF file signature"));
    }
    let options = DecoderOptions::default()
        .set_hevc_max_mdat_size(MAX_FILE_BYTES)
        .set_max_width(16384)
        .set_max_height(16384)
        .set_num_threads(1);
    let mut decoder = HeifDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(invalid)?;
    if !matches!(decoder.output_buffer_size(), Some(1..=MAX_PIXEL_BYTES)) {
        return Err(invalid("invalid or oversized pixel buffer"));
    }
    let width = decoder.width().ok_or_else(|| invalid("missing width"))? as u32;
    let height = decoder.height().ok_or_else(|| invalid("missing height"))? as u32;
    let mut pixels = decoder.decode().map_err(invalid)?;
    let color = decoder
        .colorspace()
        .ok_or_else(|| invalid("missing color space"))?;
    if decoder.is_alpha_premultiplied() && color.has_alpha() {
        // PNG expects color samples before multiplication by alpha.
        for pixel in pixels.chunks_exact_mut(color.num_components()) {
            let Some((&mut alpha, channels)) = pixel.split_last_mut() else {
                continue;
            };
            if alpha != 0 {
                for value in channels {
                    *value = ((u16::from(*value) * 255) / u16::from(alpha)).min(255) as u8;
                }
            }
        }
    }
    match color {
        ColorSpace::RGB => {
            ImageBuffer::from_raw(width, height, pixels).map(DynamicImage::ImageRgb8)
        }
        ColorSpace::RGBA => {
            ImageBuffer::from_raw(width, height, pixels).map(DynamicImage::ImageRgba8)
        }
        ColorSpace::Luma => {
            ImageBuffer::from_raw(width, height, pixels).map(DynamicImage::ImageLuma8)
        }
        ColorSpace::LumaA => {
            ImageBuffer::from_raw(width, height, pixels).map(DynamicImage::ImageLumaA8)
        }
        _ => return Err(invalid("unsupported color space")),
    }
    .ok_or_else(|| invalid("wrong pixel count"))
}
