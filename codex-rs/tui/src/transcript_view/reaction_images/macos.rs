use image::RgbaImage;
use objc2_core_foundation::{CFMutableAttributedString, CFRange, CFString};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_core_text::{CTFont, CTLine, kCTFontAttributeName};
use std::ptr;

const SIDE: u32 = 128;

pub(super) fn raster(emoji: &str) -> Option<RgbaImage> {
    let mut pixels = RgbaImage::new(SIDE, SIDE);
    let color_space = CGColorSpace::new_device_rgb()?;
    let text = CFString::from_str(emoji);
    let font_name = CFString::from_str("Apple Color Emoji");
    let attributes = CFMutableAttributedString::new(None, 0)?;

    // The bitmap borrows the pixel storage until the context is dropped.
    // Core Text receives valid ranges in UTF-16 code units and retains the font attribute.
    unsafe {
        let context = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            SIDE as usize,
            SIDE as usize,
            8,
            SIDE as usize * 4,
            Some(&color_space),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )?;
        let font = CTFont::with_name(&font_name, 64.0, ptr::null());
        CFMutableAttributedString::replace_string(
            Some(&attributes),
            CFRange {
                location: 0,
                length: 0,
            },
            Some(&text),
        );
        CFMutableAttributedString::set_attribute(
            Some(&attributes),
            CFRange {
                location: 0,
                length: emoji.encode_utf16().count() as isize,
            },
            Some(kCTFontAttributeName),
            Some(&font),
        );
        let line = CTLine::with_attributed_string(&attributes);
        CGContext::set_text_position(Some(&context), 24.0, 36.0);
        line.draw(&context);
        CGContext::flush(Some(&context));
    }

    let (mut left, mut top, mut right, mut bottom) = (SIDE, SIDE, 0, 0);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 {
            continue;
        }
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    if right <= left || bottom <= top {
        return None;
    }
    Some(image::imageops::crop_imm(&pixels, left, top, right - left, bottom - top).to_image())
}
