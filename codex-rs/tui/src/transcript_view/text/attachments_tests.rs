use super::*;
use crate::history_cell::new_user_prompt;
use crate::tui::FrameRequester;
use base64::Engine;
use codex_protocol::user_input::TextElement;
use ratatui::buffer::Buffer;
use std::io::Cursor;
use std::sync::LazyLock;

static PNG: LazyLock<Arc<str>> = LazyLock::new(|| {
    let mut bytes = Cursor::new(Vec::new());
    image::GrayImage::new(320, 320)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    format!("data:image/png;base64,{data}").into()
});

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

fn image_hits(view: &TranscriptView) -> Vec<Hit> {
    let hits = view.preview_hits();
    assert!(hits.iter().all(|hit| hit.action != Action::Remove));
    let images: Vec<_> = hits
        .iter()
        .filter(|hit| hit.action == Action::Toggle)
        .cloned()
        .collect();
    let placements = view.image_placements();
    assert_eq!(placements.len(), images.len());
    for image in &images {
        assert!(
            placements
                .iter()
                .any(|placement| placement.area == image.hover)
        );
        let controls: Vec<_> = hits.iter().filter(|hit| hit.hover == image.hover).collect();
        for (_, action) in Corners::Preview.targets(image.hover) {
            let target = controls.iter().find(|hit| hit.action == action).unwrap();
            assert_eq!(target.area.intersection(image.hover), target.area);
            assert_eq!(target.attachment, image.attachment);
            assert_eq!(target.owner, image.owner);
        }
    }
    images
}

#[tokio::test]
async fn ag_sent_images_follow_prompt_order_and_resize_without_changing_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.png");
    image::RgbImage::new(320, 320).save(&path).unwrap();
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(new_user_prompt(
        "[Image #2] then [Image #1]".into(),
        vec![
            TextElement::new((0..10).into(), None),
            TextElement::new((16..26).into(), None),
        ],
        vec![path.clone()],
        vec![Arc::clone(&PNG)],
    ))];
    let area = Rect::new(8, 2, 64, 60);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.configure_previews(9, Vec::new());
    view.render(area, &mut Buffer::empty(area), &cells);
    let original = view.layout(&cells, 0).unwrap();
    assert!(view.preview_hits().is_empty());
    for _ in 0..2 {
        draw_next(&mut view, area, &cells, true).await;
    }
    let hits = image_hits(&view);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].attachment, Attachment::File(path.into()));
    assert_eq!(hits[1].attachment, Attachment::Data(Arc::clone(&PNG)));
    assert_eq!(hits[0].area.height, 9);
    assert!(hits[0].area.right() < hits[1].area.x);
    assert_eq!(view.image_placements()[1].area, hits[1].area);
    assert_eq!(view.layout(&cells, 0).unwrap().text(), original.text());
    let short = Rect { height: 12, ..area };
    view.render(short, &mut Buffer::empty(short), &cells);
    for _ in 0..2 {
        draw_next(&mut view, short, &cells, true).await;
    }
    assert_eq!(image_hits(&view)[0].area.height, 3);
    view.render(area, &mut Buffer::empty(area), &cells);
    assert_eq!(image_hits(&view)[0].area.height, 9);
    view.configure_previews(
        9,
        vec![(hits[1].owner.unwrap(), hits[1].attachment.clone())],
    );
    view.render(area, &mut Buffer::empty(area), &cells);
    draw_next(&mut view, area, &cells, true).await;
    let wide = image_hits(&view);
    assert_eq!(wide.len(), 2);
    assert_eq!(wide[0].area.height, hits[0].area.height);
    assert!(wide[1].area.height > hits[1].area.height);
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
                vec![Arc::clone(&PNG)],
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
    let hits = image_hits(&view);
    let clicked = &hits[1];
    view.configure_previews(
        3,
        vec![(clicked.owner.unwrap(), clicked.attachment.clone())],
    );
    view.render(area, &mut Buffer::empty(area), &cells);
    draw_next(&mut view, area, &cells, false).await;
    let placements = view.image_placements();
    let expanded = placements.last().unwrap();
    assert!(expanded.area.height > 3);
    let controls = view.preview_hits();
    let selected = controls
        .iter()
        .find(|hit| hit.action == Action::Toggle && hit.owner == clicked.owner)
        .unwrap();
    assert_eq!(selected.hover, expanded.area);
    assert!(selected.area.bottom() <= area.bottom());
    view.configure_previews(3, Vec::new());
    view.render(area, &mut Buffer::empty(area), &cells);
    assert_eq!(image_hits(&view)[0].area, hits[0].area);
    assert_eq!(image_hits(&view)[1].area, clicked.area);
}

#[tokio::test]
async fn ag_reply_previews_expand_only_the_clicked_occurrence_after_resume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("screen.png");
    image::RgbImage::new(320, 320).save(&path).unwrap();
    let replay = || -> Arc<dyn HistoryCell> {
        Arc::new(crate::history_cell::AgentMarkdownCell::new(
            "![Before](screen.png)\n\nCaption\n\n![After](screen.png)".into(),
            dir.path(),
        ))
    };
    let area = Rect::new(4, 2, 70, 40);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.configure_previews(6, Vec::new());
    let cells = [replay()];
    view.render(area, &mut Buffer::empty(area), &cells);
    let original = view.layout(&cells, 0).unwrap();
    draw_next(&mut view, area, &cells, true).await;
    let thumbnails = image_hits(&view);
    assert_eq!(thumbnails.len(), 2);
    assert_ne!(thumbnails[0].owner, thumbnails[1].owner);
    assert_eq!(thumbnails[0].area.height, 6);
    let clicked = &thumbnails[1];
    view.configure_previews(
        6,
        vec![(clicked.owner.unwrap(), clicked.attachment.clone())],
    );
    view.render(area, &mut Buffer::empty(area), &cells);
    draw_next(&mut view, area, &cells, true).await;
    let expanded = image_hits(&view);
    assert_eq!(expanded[0].area.height, 6);
    assert!(expanded[1].area.height > 6);
    assert_eq!(view.layout(&cells, 0).unwrap().text(), original.text());
    let restored = [replay()];
    view.render(area, &mut Buffer::empty(area), &restored);
    draw_next(&mut view, area, &restored, true).await;
    assert_eq!(image_hits(&view)[1].area.height, 6);
    let short = Rect { height: 12, ..area };
    view.render(short, &mut Buffer::empty(short), &restored);
    draw_next(&mut view, short, &restored, true).await;
    let layout = view.layout(&restored, 0).unwrap();
    let sizes: Vec<_> = super::super::images::chat_regions(&layout)
        .map(|(_, _, image, _)| image.rows)
        .collect();
    assert_eq!(sizes, [3, 3]);
    for hit in image_hits(&view) {
        assert_eq!(hit.area.intersection(short), hit.area);
    }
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
            Arc::clone(&PNG),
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
    let hits = image_hits(&view);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].attachment, Attachment::Data(Arc::clone(&PNG)));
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

#[tokio::test]
async fn ag_sent_attachments_wrap_without_collapsing_other_images() {
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(new_user_prompt(
        "Two images".into(),
        Vec::new(),
        Vec::new(),
        vec![Arc::clone(&PNG), Arc::clone(&PNG)],
    ))];
    let wide = Rect::new(0, 0, 100, 65);
    let narrow = Rect::new(0, 0, 30, 65);
    let mut view = TranscriptView {
        image_protocol: Some(ImageProtocol::Kitty),
        ..Default::default()
    };
    view.configure_previews(3, Vec::new());
    view.render(wide, &mut Buffer::empty(wide), &cells);
    for _ in 0..2 {
        draw_next(&mut view, wide, &cells, false).await;
    }
    let original = image_hits(&view);
    assert_eq!(original.len(), 2);
    assert_eq!(original[0].area.y, original[1].area.y);
    let expanded: Vec<_> = original
        .iter()
        .map(|hit| (hit.owner.unwrap(), hit.attachment.clone()))
        .collect();
    view.configure_previews(3, expanded.clone());
    view.render(wide, &mut Buffer::empty(wide), &cells);
    for _ in 0..2 {
        draw_next(&mut view, wide, &cells, false).await;
    }
    let both = image_hits(&view);
    assert_eq!(both.len(), 2);
    assert!(
        both.iter()
            .all(|hit| hit.area.height > original[0].area.height)
    );
    assert_eq!(both[0].area.y, both[1].area.y);
    let blank = view
        .preview_hits()
        .into_iter()
        .filter(|hit| hit.action == Action::CollapseRow)
        .collect::<Vec<_>>();
    assert_eq!(blank.len(), 2);
    assert_eq!(blank[0].area, blank[1].area);
    view.configure_previews(3, vec![expanded[1].clone()]);
    view.render(wide, &mut Buffer::empty(wide), &cells);
    let mixed = image_hits(&view);
    assert_eq!(mixed[0].area.height, original[0].area.height);
    assert_eq!(mixed[1].area.height, both[1].area.height);
    view.configure_previews(3, expanded);
    view.render(narrow, &mut Buffer::empty(narrow), &cells);
    for _ in 0..2 {
        draw_next(&mut view, narrow, &cells, false).await;
    }
    let wrapped = image_hits(&view);
    assert_eq!(wrapped.len(), 2);
    assert!(wrapped[0].area.bottom() < wrapped[1].area.y);
}
