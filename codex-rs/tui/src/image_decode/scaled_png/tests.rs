use crate::image_decode::preview_bytes;

#[test]
fn ag_large_screenshot_preserves_color_transparency_and_dimensions() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 4636, 2188);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fastest);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    let row = [16, 80, 128, 192].repeat(4636);
    for _ in 0..2188 {
        std::io::Write::write_all(&mut stream, &row)?;
    }
    stream.finish()?;
    writer.finish()?;
    let preview = preview_bytes(&bytes)?;
    assert_eq!(preview.size, (4636, 2188));
    assert_eq!(preview.image.width(), 768);
    assert_eq!(preview.image.height(), 362);
    let tile = preview.thumbnail(48, 48).into_rgba8();
    assert_eq!(tile.get_pixel(10, 10).0, [16, 80, 128, 192]);
    assert!(preview_bytes(&bytes[..bytes.len() / 2]).is_err());
    Ok(())
}
