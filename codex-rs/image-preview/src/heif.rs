//! [ag] Recognize HEIF sources and bound the decoder's file and pixel buffers.
use std::path::Path;

pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
// A 48 megapixel camera image can include an alpha channel.
const MAX_PIXEL_BYTES: usize = 192 * 1024 * 1024;

pub fn has_extension(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["heic", "heiv", "heif"]
            .iter()
            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    })
}

pub fn has_header(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp")
        && matches!(
            bytes.get(8..12),
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1")
        )
}

pub fn accepts_buffer(size: Option<usize>) -> bool {
    matches!(size, Some(1..=MAX_PIXEL_BYTES))
}
