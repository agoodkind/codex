use super::*;
use crate::image_decode::Preview;
use crate::pets::ImageProtocol;
use crate::transcript_image::attachments::Surface;
use crate::transcript_image::attachments::render_attachment;
use ratatui::layout::Rect;

#[test]
fn ag_attachment_preview_sixel_uses_windows_cell_reports() {
    let report = Report(AtomicU32::new(0));
    let preview = Preview {
        image: image::DynamicImage::new_rgb8(90, 45),
        size: (90, 45),
    };
    let area = Rect::new(0, 0, 6, 3);
    let render = || {
        render_attachment(
            &preview,
            ImageProtocol::Sixel,
            report.pixels(),
            area,
            Surface::Inline,
        )
    };
    assert!(render().is_none());
    assert!(matches!(report.update(9, 20), Some(TuiEvent::Draw)));
    assert_eq!(render().unwrap().pixels.dimensions(), (54, 40));
    assert!(report.update(9, 20).is_none());
    assert!(report.update(0, 20).is_none());
    assert!(report.update(u16::MAX, 200).is_none());
    assert_eq!(report.pixels(), Some((9, 20)));
    assert!(matches!(report.update(11, 24), Some(TuiEvent::Draw)));
    assert_eq!(render().unwrap().pixels.dimensions(), (66, 48));
}
