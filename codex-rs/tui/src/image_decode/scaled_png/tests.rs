use crate::image_decode::preview_bytes;

#[test]
fn ag_fullscreen_preserves_fine_detail_in_large_screenshots() -> anyhow::Result<()> {
    use crate::pets::ImageProtocol;
    use crate::transcript_image::attachments;
    use base64::Engine;
    use ratatui::layout::Rect;

    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 4032, 2720);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fastest);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    let row = [
        0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
    ]
    .repeat(1008);
    for _ in 0..2720 {
        std::io::Write::write_all(&mut stream, &row)?;
    }
    stream.finish()?;
    writer.finish()?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let source = attachments::Attachment::Data(data.into());
    let preview = attachments::fullscreen(&source).unwrap();
    let tile = attachments::render_attachment(
        &preview,
        ImageProtocol::Kitty,
        Some((2, 6)),
        Rect::new(0, 0, 1009, 227),
        attachments::Surface::Lightbox,
    )
    .unwrap();
    assert_eq!(tile.pixels.dimensions(), (2018, 1362));
    assert_eq!(tile.pixels[(1, 1)].0, [0, 0, 0, 255]);
    assert_eq!(tile.pixels[(2, 1)].0, [255, 255, 255, 255]);
    Ok(())
}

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
