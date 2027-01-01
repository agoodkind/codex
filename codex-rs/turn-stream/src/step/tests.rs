use super::StepInput;
use super::StepSelection;

fn empty_continuation() -> StepInput {
    StepInput {
        guardian_selected: false,
        input_has_additional_context: false,
        continuation: true,
        can_drain_input: true,
        drained_input: false,
        instant_interrupt: true,
    }
}

#[test]
fn ag_guardian_selection_takes_precedence_over_hooks_and_steers() {
    let selection = StepSelection::select(StepInput {
        guardian_selected: true,
        input_has_additional_context: true,
        ..empty_continuation()
    });

    assert_eq!(selection, StepSelection::Immediate);
    assert!(!selection.is_speculative());
    assert!(!selection.retry_before_sampling(true));
}

#[test]
fn ag_input_hooks_hold_current_settings_without_retrying_sampling() {
    let selection = StepSelection::select(StepInput {
        input_has_additional_context: true,
        ..empty_continuation()
    });

    assert_eq!(selection, StepSelection::AfterInputHooks);
    assert!(selection.is_speculative());
    assert!(!selection.retry_before_sampling(true));
}

#[test]
fn ag_only_empty_continuations_retry_sampling_when_a_steer_arrives() {
    let selection = StepSelection::select(empty_continuation());
    assert_eq!(selection, StepSelection::AfterSteerCheck);
    assert!(selection.is_speculative());
    assert!(!selection.retry_before_sampling(false));
    assert!(selection.retry_before_sampling(true));

    for input in [
        StepInput {
            continuation: false,
            ..empty_continuation()
        },
        StepInput {
            can_drain_input: false,
            ..empty_continuation()
        },
        StepInput {
            drained_input: true,
            ..empty_continuation()
        },
        StepInput {
            instant_interrupt: false,
            ..empty_continuation()
        },
    ] {
        let selection = StepSelection::select(input);
        assert_eq!(selection, StepSelection::Immediate);
        assert!(!selection.retry_before_sampling(true));
    }
}
