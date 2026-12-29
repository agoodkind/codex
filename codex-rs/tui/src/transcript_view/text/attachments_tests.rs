use super::*;
use crate::history_cell::new_user_prompt;
use crate::tui::FrameRequester;
use codex_protocol::user_input::TextElement;
use ratatui::buffer::Buffer;

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

async fn draw_next(
    view: &mut TranscriptView,
    area: Rect,
    cells: &[Arc<dyn HistoryCell>],
    local: bool,
) {
    let (frames, mut rx) = FrameRequester::test_channel();
    view.request_visible_images(&frames, async move { local });
    drop(frames);
    rx.recv()
        .await
        .expect("a visible attachment should request a redraw");
    view.render(area, &mut Buffer::empty(area), cells);
}

#[tokio::test]
async fn ag_sent_images_follow_prompt_order_and_resize_without_changing_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.png");
    image::RgbImage::new(4, 4).save(&path).unwrap();
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(new_user_prompt(
        "[Image #2] then [Image #1]".into(),
        vec![
            TextElement::new((0..10).into(), None),
            TextElement::new((16..26).into(), None),
        ],
        vec![path.clone()],
        vec![PNG.into()],
    ))];
    let area = Rect::new(8, 2, 64, 30);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.configure_previews(9, None);
    view.render(area, &mut Buffer::empty(area), &cells);
    let original = view.layout(&cells, 0).unwrap();
    assert!(view.preview_hits().is_empty());
    for _ in 0..2 {
        draw_next(&mut view, area, &cells, true).await;
    }
    let hits = view.preview_hits();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].attachment, Attachment::File(path.into()));
    assert_eq!(hits[1].attachment, Attachment::Data(PNG.into()));
    assert_eq!(hits[0].area.height, 9);
    assert!(hits[0].area.right() < hits[1].area.x);
    assert_eq!(view.image_placements()[1].area, hits[1].area);
    assert_eq!(view.layout(&cells, 0).unwrap().text(), original.text());
    let short = Rect { height: 12, ..area };
    view.render(short, &mut Buffer::empty(short), &cells);
    for _ in 0..2 {
        draw_next(&mut view, short, &cells, true).await;
    }
    assert_eq!(view.preview_hits()[0].area.height, 3);
    view.render(area, &mut Buffer::empty(area), &cells);
    assert_eq!(view.preview_hits()[0].area.height, 9);
    view.configure_previews(
        9,
        Some((hits[1].owner.unwrap(), hits[1].attachment.clone())),
    );
    view.render(area, &mut Buffer::empty(area), &cells);
    draw_next(&mut view, area, &cells, true).await;
    assert_eq!(view.image_placements().len(), 1);
    let controls = view.preview_hits();
    assert_eq!(controls.len(), 3);
    assert_eq!(controls[0].action, Action::Toggle);
    assert_eq!(controls[1].action, Action::Fullscreen);
    assert_eq!(controls[2].action, Action::External);
    assert!(
        controls
            .iter()
            .all(|hit| hit.attachment == hits[1].attachment)
    );
    assert!(controls[0].area.height > hits[1].area.height);
    assert_eq!(view.layout(&cells, 0).unwrap().text(), original.text());
}

#[tokio::test]
async fn ag_sent_images_expand_only_the_clicked_prompt() {
    let cells: Vec<Arc<dyn HistoryCell>> = ["First", "Second"]
        .into_iter()
        .map(|message| {
            Arc::new(new_user_prompt(
                message.into(),
                Vec::new(),
                Vec::new(),
                vec![PNG.into()],
            )) as Arc<dyn HistoryCell>
        })
        .collect();
    let area = Rect::new(4, 3, 60, 14);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.jump_to_beginning(&cells);
    view.render(area, &mut Buffer::empty(area), &cells);
    for _ in 0..2 {
        draw_next(&mut view, area, &cells, false).await;
    }
    let hits = view.preview_hits();
    let clicked = &hits[1];
    view.configure_previews(
        3,
        Some((clicked.owner.unwrap(), clicked.attachment.clone())),
    );
    view.render(area, &mut Buffer::empty(area), &cells);
    draw_next(&mut view, area, &cells, false).await;
    let placements = view.image_placements();
    let expanded = placements.last().unwrap();
    assert!(expanded.area.height > 3);
    let controls = view.preview_hits();
    let external = controls.last().unwrap();
    assert_eq!(external.action, Action::External);
    assert_eq!(external.owner, clicked.owner);
    assert!(external.area.bottom() <= area.bottom());
    view.configure_previews(3, None);
    view.render(area, &mut Buffer::empty(area), &cells);
    assert_eq!(view.preview_hits()[0].area, hits[0].area);
    assert_eq!(view.preview_hits()[1].area, clicked.area);
}

#[tokio::test]
async fn ag_sent_images_skip_remote_files_and_unreadable_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remote.png");
    image::RgbImage::new(4, 4).save(&path).unwrap();
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(new_user_prompt(
        String::new(),
        Vec::new(),
        vec![path],
        vec![
            "https://example.com/image.png".into(),
            "data:image/png;base64,invalid".into(),
            PNG.into(),
        ],
    ))];
    let area = Rect::new(0, 0, 64, 20);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.render(area, &mut Buffer::empty(area), &cells);
    for _ in 0..3 {
        draw_next(&mut view, area, &cells, false).await;
    }
    let hits = view.preview_hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].attachment, Attachment::Data(PNG.into()));
    let mut buffer = Buffer::empty(area);
    view.render(area, &mut buffer, &cells);
    let y = hits[0].area.y + hits[0].area.height / 2;
    let row: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
    assert_eq!(row.trim(), "[Image #2]");
    let layout = view.layout(&cells, 0).unwrap();
    for index in 1..=4 {
        assert_eq!(
            layout
                .text()
                .matches(&local_image_label_text(index))
                .count(),
            1
        );
    }
}
