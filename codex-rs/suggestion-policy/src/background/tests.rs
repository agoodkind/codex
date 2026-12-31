use super::*;

#[test]
fn ag_hidden_threads_are_scoped_to_the_backend_before_and_after_registration() {
    let mut hidden = VecDeque::new();
    let key = (1, "prompt");
    let started = Event::Started {
        ephemeral: true,
        suggestion: true,
    };
    assert_eq!(route(&mut hidden, key, false, started), Route::Hide);
    assert_eq!(
        route(&mut hidden, (2, "prompt"), false, Event::Other),
        Route::Visible
    );
    for event in [
        Event::ItemCompleted,
        Event::TurnCompleted,
        Event::Usage,
        Event::ProviderLimits,
    ] {
        assert_eq!(route(&mut hidden, key, true, event), Route::Forward);
    }
    assert_eq!(route(&mut hidden, key, true, Event::Other), Route::Hide);
    assert_eq!(
        route(&mut hidden, key, false, Event::TurnCompleted),
        Route::Hide
    );
}

#[test]
fn ag_only_ephemeral_suggestion_starts_enter_the_bounded_history() {
    let mut hidden = VecDeque::new();
    for (ephemeral, suggestion) in [(false, true), (true, false)] {
        let event = Event::Started {
            ephemeral,
            suggestion,
        };
        assert_eq!(route(&mut hidden, 0, false, event), Route::Visible);
    }
    for id in 0..=HIDDEN_THREADS {
        route(
            &mut hidden,
            id,
            false,
            Event::Started {
                ephemeral: true,
                suggestion: true,
            },
        );
    }
    assert_eq!(route(&mut hidden, 0, false, Event::Other), Route::Visible);
    assert_eq!(route(&mut hidden, 1, false, Event::Other), Route::Hide);
}

#[test]
fn ag_only_current_automatic_requests_load_a_saved_suggestion_once() {
    let ready = || Request {
        same_thread: true,
        model_available: true,
        manual: false,
        automatic_enabled: true,
        temporary_side: false,
        ephemeral: false,
    };
    assert_eq!(ready().cache(false), Some(Cache::Persistent { load: true }));
    assert_eq!(ready().cache(true), Some(Cache::Persistent { load: false }));
    assert_eq!(
        Request {
            same_thread: false,
            ..ready()
        }
        .cache(false),
        None
    );
    assert_eq!(
        Request {
            model_available: false,
            ..ready()
        }
        .cache(false),
        None
    );
    assert_eq!(
        Request {
            automatic_enabled: false,
            ..ready()
        }
        .cache(false),
        None
    );
    assert_eq!(
        Request {
            automatic_enabled: false,
            manual: true,
            ..ready()
        }
        .cache(false),
        Some(Cache::Persistent { load: false })
    );
    assert_eq!(
        Request {
            ephemeral: true,
            ..ready()
        }
        .cache(false),
        Some(Cache::Memory)
    );
    assert_eq!(
        Request {
            temporary_side: true,
            ..ready()
        }
        .cache(false),
        Some(Cache::Memory)
    );
}

#[test]
fn ag_temporary_suggestions_use_the_selected_accounts_tier_and_effort() {
    let select = |id| provider(id, "active", &1, Some("fast"), || Some(&2));
    assert_eq!(select("active"), (Some(&1), Some("fast".to_owned())));
    assert_eq!(select("other"), (Some(&2), None));
    assert!(use_low_effort(true, false, || false));
    assert!(use_low_effort(false, true, || true));
    assert!(!use_low_effort(false, true, || false));
    assert!(!use_low_effort(false, false, || true));
}
