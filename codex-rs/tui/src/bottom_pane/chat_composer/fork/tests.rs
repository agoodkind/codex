//! [ag] Composer tests for chat mentions and stashed drafts.

use super::*;
use crate::bottom_pane::chat_composer::test_support::new_test_composer;
use crate::bottom_pane::chat_composer::tests::test_skill_binding;

#[test]
fn ag_remove_draft_image_preserves_caption_and_undo_restores_the_attachment() {
    let (mut composer, _events) = new_test_composer();
    composer.config.undo_enabled = true;
    let repeated = PathBuf::from("photo.png");
    let third = PathBuf::from("other.png");
    composer.insert_str("Literal [Image #2]: ");
    composer.attach_image(repeated.clone());
    composer.insert_str(" before ");
    composer.attach_image(repeated.clone());
    composer.insert_str(" after ");
    composer.attach_image(third.clone());
    let second = composer.local_images()[1].clone();
    let original = composer.draft_snapshot();
    assert!(composer.remove_draft_image(&second));
    assert_eq!(
        composer.current_text(),
        "Literal [Image #2]: [Image #1] before after [Image #2]"
    );
    assert!(!composer.remove_draft_image(&second));
    composer.handle_key_event(KeyCode::F(7).into());
    assert_eq!(composer.draft_snapshot(), original);
    assert!(composer.remove_draft_image(&second));
    let (result, _) = composer.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(result, InputResult::Submitted { .. }));
    assert_eq!(
        composer.take_recent_submission_images(),
        vec![repeated, third]
    );
}

#[test]
fn ag_chat_mentions_search_until_all_sources_reply() {
    use crate::task_mentions::ChatSearchStatus;
    use ratatui::widgets::WidgetRef;

    let (mut composer, _events) = new_test_composer();
    composer.set_mentions_v2_enabled(true);
    composer.set_task_mentions_enabled(true);
    let render = |composer: &ChatComposer| {
        let ActivePopup::MentionV2(popup) = &composer.popups.active else {
            panic!("expected the mention picker");
        };
        let mut buffer = Buffer::empty(Rect::new(0, 0, 80, popup.calculate_required_height(80)));
        popup.render_ref(buffer.area, &mut buffer);
        buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>()
    };
    composer.insert_str("@");
    assert!(render(&composer).contains("Searching…"));
    composer.set_chat_search_status(ChatSearchStatus::Searching);
    composer.on_task_search_result(Some(""), false, Vec::new());
    assert!(render(&composer).contains("Searching…"));
    composer.set_chat_search_status(ChatSearchStatus::Complete);
    composer.on_task_search_result(Some(""), true, Vec::new());
    assert!(render(&composer).contains("No matches"));

    composer.insert_str("resume");
    assert!(render(&composer).contains("Searching…"));
    composer.on_task_search_result(
        Some("resume"),
        false,
        vec![crate::task_mentions::TaskMention {
            updated_at: None,
            thread_id: "destination".into(),
            title: "resume-engine".into(),
            label_style: crate::thread_label::ThreadLabelStyle::Plain,
            cwd: String::new(),
        }],
    );
    let results = render(&composer);
    assert!(results.contains("resume-engine"));
    assert!(!results.contains("Searching…"));
}

#[test]
fn ag_chat_mentions_browse_and_filter_the_same_chat() {
    for query in ["", "resume-engi"] {
        let (mut composer, mut events) = new_test_composer();
        composer.set_mentions_v2_enabled(true);
        composer.set_task_mentions_enabled(true);
        composer.insert_str(&format!("Read @{query}"));
        assert!(composer.chat_search_open(query));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok()).any(|event| {
                matches!(event, AppEvent::StartFileSearch(value) if value == query)
            })
        );
        composer.on_task_search_result(
            Some(query),
            false,
            vec![crate::task_mentions::TaskMention {
                updated_at: None,
                thread_id: "destination".into(),
                title: "resume-engine-ci-cutover".into(),
                label_style: crate::thread_label::ThreadLabelStyle::Plain,
                cwd: "/project".into(),
            }],
        );
        composer.handle_key_event(KeyCode::Enter.into());
        assert!(matches!(
            composer.mention_bindings().as_slice(),
            [MentionBinding { mention, path, .. }]
                if mention == "resume-engine-ci-cutover" && path == "thread://destination"
        ));
        assert!(!composer.chat_search_open(query));
    }
}

#[test]
fn ag_stash_restores_a_rich_draft_after_sending_another_message() {
    let (mut composer, _rx) = new_test_composer();
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    composer.set_text_content_with_mention_bindings(
        "Review $audit\n".into(),
        Vec::new(),
        Vec::new(),
        vec![test_skill_binding("audit")],
    );
    composer.set_current_cursor(composer.current_text().len());
    let pasted = "x".repeat(LARGE_PASTE_CHAR_THRESHOLD + 1);
    composer.handle_paste(pasted.clone());
    composer.set_remote_image_urls(vec!["https://example.com/image.png".into()]);
    composer.set_current_cursor(3);
    let original = composer.snapshot_draft();

    assert!(matches!(
        composer.handle_key_event(stash).0,
        InputResult::None
    ));
    assert!(composer.is_empty());
    assert!(
        composer
            .history
            .navigate_up(&composer.app_event_tx)
            .is_none()
    );
    composer.handle_paste("Second draft".into());
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "Second draft");
    let (result, _) = composer.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(result, InputResult::Submitted { text, .. } if text == "Second draft"));

    composer.handle_key_event(stash);
    assert_eq!(composer.snapshot_draft(), original);
    assert_eq!(
        composer.current_text_with_pending(),
        format!("Review $audit\n{pasted}")
    );
    assert_eq!(
        composer.mention_bindings(),
        vec![test_skill_binding("audit")]
    );
}

#[test]
fn ag_stash_flushes_typing_and_preserves_history_search_navigation() {
    let (mut composer, _rx) = new_test_composer();
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let search = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    composer.handle_key_event(stash);
    composer.handle_key_event(KeyCode::Char('x').into());
    composer.handle_key_event(stash);
    assert!(composer.is_empty());
    for entry in ["test first", "test second"] {
        composer
            .history
            .record_local_submission(HistoryEntry::new(entry.into()));
    }
    composer.handle_key_event(search);
    composer.handle_key_event(KeyCode::Char('t').into());
    composer.handle_key_event(search);
    assert_eq!(composer.current_text(), "test first");
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "test second");
    composer.handle_key_event(KeyCode::Esc.into());
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "x");
}
