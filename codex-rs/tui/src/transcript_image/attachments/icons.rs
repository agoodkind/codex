//! [ag] Draw the viewer controls directly over the image.
use super::Action;
use image::RgbaImage;
use ratatui::layout::Rect;
use resvg::tiny_skia;
use resvg::usvg;
use std::sync::LazyLock;

static REMOVE: LazyLock<usvg::Tree> =
    LazyLock::new(|| parse(include_bytes!("../../../assets/image-viewer/remove.svg")));
static CLOSE: LazyLock<usvg::Tree> =
    LazyLock::new(|| parse(include_bytes!("../../../assets/image-viewer/close.svg")));
static FULLSCREEN: LazyLock<usvg::Tree> = LazyLock::new(|| {
    parse(include_bytes!(
        "../../../assets/image-viewer/fullscreen.svg"
    ))
});
static EXTERNAL: LazyLock<usvg::Tree> = LazyLock::new(|| {
    parse(include_bytes!(
        "../../../assets/image-viewer/open-external.svg"
    ))
});

#[expect(clippy::expect_used, reason = "The viewer only loads bundled SVGs.")]
fn parse(svg: &'static [u8]) -> usvg::Tree {
    usvg::Tree::from_data(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .expect("the bundled image viewer icon must be valid SVG")
}

#[expect(
    clippy::expect_used,
    reason = "Each nonempty icon uses the dimensions of its own bounded pixel buffer."
)]
pub(crate) fn paint(pixels: &mut RgbaImage, area: Rect, action: Action, draft_lightbox: bool) {
    let tree = match action {
        Action::External => &*EXTERNAL,
        Action::Fullscreen => &*FULLSCREEN,
        Action::Remove if draft_lightbox => &*REMOVE,
        Action::Remove | Action::Toggle => &*CLOSE,
    };
    let side = area.width.min(area.height);
    if side == 0 {
        return;
    }
    let x = i64::from(area.x) + i64::from((area.width - side) / 2);
    let y = i64::from(area.y) + i64::from((area.height - side) / 2);
    let scale = f32::from(side) / tree.size().width();
    let edge = u32::from(side);
    let mut icon = tiny_skia::Pixmap::new(edge, edge).expect("invalid icon dimensions");
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut icon.as_mut(),
    );
    // The image crate expects straight alpha when blending the translucent backing.
    let icon = RgbaImage::from_raw(edge, edge, icon.take_demultiplied())
        .expect("the icon raster must contain one RGBA pixel per sample");
    image::imageops::overlay(pixels, &icon, x, y);
}
