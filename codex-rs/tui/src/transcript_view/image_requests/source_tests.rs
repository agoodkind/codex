use super::*;
use crate::transcript_view::text::detail::Detail;
use crate::transcript_view::text::images;
use crate::transcript_view::text::tools::ToolBody;

#[test]
fn ag_inline_tool_images_follow_their_call_without_opening_paths() {
    let mut body = ToolBody::default();
    let mut cache = TranscriptImages::default();
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    for data in [png, "invalid image", png] {
        body.append(vec!["Image".into()], false);
        body.image(data.into());
    }
    body.control("command:second".into(), "▸ Second call".into());
    let layout = body.layout(
        Detail::Nested,
        Vec::new(),
        40,
        None,
        "▾ Tools".into(),
        /*outcomes*/ false,
    );
    let layout = layout
        .refresh_live_images(ImageProtocol::Kitty, None, &mut cache)
        .unwrap();
    for request in images::visible_requests(&layout, 0..layout.row_count()) {
        assert!(request.independent_of_workspace());
        assert!(request.source.file().is_none());
        let preview = request.inline_preview();
        cache.cache.push((
            request.clone(),
            Pixels {
                file: None,
                preview,
                fitted: None,
            },
        ));
    }
    let layout = layout
        .refresh_live_images(ImageProtocol::Kitty, None, &mut cache)
        .unwrap();
    let regions: Vec<_> = images::regions(&layout).collect();
    assert_eq!(regions.len(), 2);
    let (last, _, image) = regions[1];
    assert_eq!(
        layout
            .tool_control(last + usize::from(image.rows))
            .map(String::as_str),
        Some("command:second")
    );
    assert_eq!(layout.text(), "Image\nImage\nImage");
}
