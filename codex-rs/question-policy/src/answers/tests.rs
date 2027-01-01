use super::*;

#[test]
fn ag_skip_replies_to_only_the_selected_question() {
    let pages = [("first", "turn-1"), ("second", "turn-2")];
    let skip = skip(
        &pages,
        1,
        |&(id, turn)| Question {
            id,
            turn,
            title: "Title",
        },
        |id, _, _| id.to_owned(),
    )
    .unwrap();
    assert_eq!(skip.question_id, "second");
    assert_eq!(skip.turn_id, "turn-2");
    assert_eq!(skip.reply, "second");
}

#[test]
fn ag_recovered_draft_bounds_the_title_before_quoting() {
    let prefix = "t".repeat(511);
    let title = format!("{prefix}界");
    assert_eq!(
        recovered_draft(&title, "  draft ", |text| format!("> {text}")),
        Some(format!("> {prefix}…\n\ndraft"))
    );
    assert_eq!(recovered_draft(&title, "  ", str::to_owned), None);
}

#[test]
fn ag_restore_keeps_saved_pages_and_legacy_receipts() {
    let mut pages = vec![("a", "draft")];
    let mut seen = HashSet::from(["a".to_owned()]);
    merge_pending(
        &mut pages,
        &mut seen,
        vec![("a", "new"), ("b", "other")],
        HashSet::from(["a".to_owned(), "b".to_owned()]),
        |page| page.0,
    );
    assert_eq!(pages, [("a", "draft"), ("b", "other")]);
    assert!(valid_selection(0, 0));
    assert!(!valid_selection(pages.len(), 2));
    assert!(should_save(&HashSet::new(), &seen));
    assert!(handled(&seen, "question", |_| Some((
        "request_user_input_async".into(),
        "b".into(),
        0
    ))));
    assert!(!handled(&seen, "question", |_| Some((
        "other".into(),
        "b".into(),
        0
    ))));
}
