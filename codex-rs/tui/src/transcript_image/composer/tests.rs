use super::*;
use image::DynamicImage;
use pretty_assertions::assert_eq;

fn solid(width: u32, height: u32) -> Preview {
    Preview {
        image: DynamicImage::new_rgb8(width, height),
        size: (width, height),
    }
}

fn content_size(tile: &TranscriptImage) -> (usize, usize) {
    let pixels = &tile.pixels;
    let black = Rgba([0, 0, 0, 255]);
    let width = (1..pixels.width() - 1)
        .filter(|&x| *pixels.get_pixel(x, pixels.height() / 2) == black)
        .count();
    let height = (1..pixels.height() - 1)
        .filter(|&y| *pixels.get_pixel(pixels.width() / 2, y) == black)
        .count();
    (width, height)
}

#[test]
fn ag_expanded_portrait_uses_the_full_height_between_borders() {
    let screenshot = solid(1512, 2316);
    for protocol in [
        ImageProtocol::Kitty,
        ImageProtocol::KittyLocalFile,
        ImageProtocol::Sixel,
    ] {
        let tile =
            TileStyle::render(&screenshot, protocol, (14, 32), Rect::new(0, 0, 96, 14)).unwrap();
        assert_eq!(tile.pixels.dimensions(), (1344, 448));
        assert_eq!(content_size(&tile), (291, 446));
    }
}

#[test]
fn ag_fullscreen_preserves_aspect_ratio_and_small_originals() {
    for (size, expected) in [
        ((2000, 1000), (1598, 799)),
        ((1200, 1200), (998, 998)),
        ((60, 45), (60, 45)),
    ] {
        let tile = TileStyle::render(
            &solid(size.0, size.1),
            ImageProtocol::Kitty,
            (16, 20),
            Rect::new(0, 0, 100, 50),
        )
        .unwrap();
        assert_eq!(content_size(&tile), expected);
    }
}

#[test]
fn ag_fullscreen_fits_a_reduced_decode_to_the_original_aspect_ratio() {
    let preview = Preview {
        image: DynamicImage::new_rgb8(768, 614),
        size: (3300, 2640),
    };
    let area = Rect::new(0, 0, 100, 50);
    let tile = TileStyle::render(&preview, ImageProtocol::Kitty, (14, 20), area).unwrap();
    assert_eq!(content_size(&tile), (1248, 998));
}

#[test]
fn ag_oversized_attachments_respect_the_pixel_budget() {
    let area = Rect::new(0, 0, 250, 125);
    let cells = (20, 32);
    let source = solid(3300, 2640);
    for protocol in [ImageProtocol::Kitty, ImageProtocol::Sixel] {
        let tile = TileStyle::render(&source, protocol, cells, area).unwrap();
        let rendered = tile.centered_in(area);
        let (width, height) = tile.pixels.dimensions();
        assert!(width * height <= 8_000_000);
        assert!(width > 3000);
        if protocol == ImageProtocol::Sixel {
            assert_eq!(width, u32::from(rendered.width) * cells.0);
            assert_eq!(height, u32::from(rendered.height) * cells.1);
        }
    }
}

#[test]
fn ag_wide_margins_do_not_reduce_portrait_detail() {
    let area = Rect::new(2, 1, 300, 50);
    let tile = TileStyle::render(&solid(900, 1600), ImageProtocol::Kitty, (20, 32), area).unwrap();
    assert_eq!(content_size(&tile), (899, 1598));
    let placement = tile.centered_in(area);
    assert_eq!(placement.y, area.y);
    assert_eq!(placement.x - area.x, area.right() - placement.right());
}
