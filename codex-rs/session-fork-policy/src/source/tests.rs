use super::*;

fn request(intent: Intent) -> Request {
    Request {
        intent,
        ephemeral: false,
        attached: false,
        exclude_turns: true,
        has_path_or_cutoff: false,
        defer_goal: false,
    }
}

#[test]
fn ag_side_chat_promotion_rejects_partial_or_attached_copies() {
    let promote = || request(Intent::PromoteSideChat);
    assert_eq!(promote().source(), Ok(Source::SideChat));
    for invalid in [
        Request {
            ephemeral: true,
            ..promote()
        },
        Request {
            attached: true,
            ..promote()
        },
        Request {
            has_path_or_cutoff: true,
            ..promote()
        },
        Request {
            defer_goal: true,
            ..promote()
        },
    ] {
        assert!(invalid.source().is_err());
    }
}

#[test]
fn ag_only_complete_temporary_suggestions_try_a_live_chat() {
    let suggestion = || Request {
        ephemeral: true,
        ..request(Intent::SuggestPrompt)
    };
    assert_eq!(suggestion().source(), Ok(Source::TryTemporaryChat));
    for stored in [
        request(Intent::SuggestPrompt),
        Request {
            intent: Intent::Other,
            ..suggestion()
        },
        Request {
            exclude_turns: false,
            ..suggestion()
        },
        Request {
            has_path_or_cutoff: true,
            ..suggestion()
        },
    ] {
        assert_eq!(stored.source(), Ok(Source::Stored));
    }
}

#[test]
fn ag_fork_provider_override_never_inherits_the_parent_model() {
    let parent = ParentModel {
        provider: "original".into(),
        model: Some("parent".into()),
    };
    let mut provider = None;
    let mut model = None;
    parent.inherit(&mut provider, &mut model, |key| key == "model_provider");
    assert_eq!((provider.as_deref(), model.as_deref()), (None, None));
    parent.inherit(&mut provider, &mut model, |key| key == "model");
    assert_eq!(
        (provider.as_deref(), model.as_deref()),
        (Some("original"), None)
    );
    parent.inherit(&mut provider, &mut model, |_| false);
    assert!(model.is_none());
    provider = None;
    parent.inherit(&mut provider, &mut model, |_| false);
    assert_eq!(model.as_deref(), Some("parent"));
}

#[test]
fn ag_live_fork_history_precedes_persisted_sources() {
    assert!(matches!(
        History::select(Some("live"), || panic!("live history takes precedence")),
        History::Live("live")
    ));
    assert!(matches!(
        History::select(None, || Some("indexed")),
        History::Prepared("indexed")
    ));
    assert!(matches!(
        History::<&str>::select(None, || None),
        History::Stored
    ));
}

#[test]
fn ag_fork_preview_uses_preparation_when_a_cutoff_changes_saved_history() {
    let preview = Preview {
        saved: Some("saved"),
        has_cutoff: true,
        paginated: true,
        ephemeral: false,
    };
    assert_eq!(
        preview.inherit(
            || Some("before cutoff".to_owned()),
            || panic!("prepared preview takes precedence")
        ),
        "before cutoff"
    );
    assert_eq!(
        working_directory(Some("side"), || panic!("live cwd takes precedence")),
        Some("side")
    );
}
