use super::Action;
use super::Source;
use super::Transfer;

fn prompt() -> Transfer<'static> {
    Transfer {
        source: Source::Prompt,
        unsent: true,
        action: Action::Plain("follow-up"),
        preparing_images: false,
        pending_start: false,
        rejected_steers: false,
    }
}

#[test]
fn ag_retiring_server_transfers_only_unsent_prompts() {
    assert!(prompt().allowed());
    assert!(
        Transfer {
            action: Action::Literal,
            ..prompt()
        }
        .allowed()
    );
    for action in [Action::Plain("!pwd"), Action::Command] {
        assert!(!Transfer { action, ..prompt() }.allowed());
    }
    assert!(
        !Transfer {
            source: Source::DirectEnter,
            ..prompt()
        }
        .allowed()
    );
    assert!(
        !Transfer {
            unsent: false,
            ..prompt()
        }
        .allowed()
    );
}

#[test]
fn ag_transfer_waits_for_earlier_work() {
    assert!(
        !Transfer {
            preparing_images: true,
            ..prompt()
        }
        .allowed()
    );
    assert!(
        !Transfer {
            pending_start: true,
            ..prompt()
        }
        .allowed()
    );
    assert!(
        !Transfer {
            rejected_steers: true,
            ..prompt()
        }
        .allowed()
    );
}

#[test]
fn ag_input_priority_leaves_stash_available_after_history_search_closes() {
    use crate::ComposerShortcut;

    assert!(matches!(
        crate::composer_shortcut(
            true,
            || panic!("unexpected Vim check"),
            || panic!("unexpected stash check")
        ),
        ComposerShortcut::HistorySearch
    ));
    assert!(matches!(
        crate::composer_shortcut(false, || false, || true),
        ComposerShortcut::Stash
    ));
}

#[test]
fn ag_recalled_messages_keep_their_original_history_records() {
    let (selected, remaining) = crate::waiting::partition_records(
        [1, 2, 3],
        ["first", "second"].into_iter(),
        || "missing",
        |message| *message != 2,
    );
    assert_eq!(selected, vec![(1, "first"), (3, "missing")]);
    assert_eq!(remaining, vec![(2, "second")]);
}
