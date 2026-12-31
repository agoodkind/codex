use super::*;

#[test]
fn ag_partial_handoffs_preserve_local_steer_targets() {
    let receipt = |cloud| restore("message".into(), Some("turn".into()), cloud);
    assert!(
        matches!(receipt(false), Receipt::HeldSteer { client_id, turn_id } if client_id == "message" && turn_id == "turn")
    );
    assert!(matches!(receipt(true), Receipt::Unconfirmed(id) if id == "message"));
    assert!(matches!(
        restore("message".into(), None, false),
        Receipt::Unconfirmed(_)
    ));
}

#[test]
fn ag_interruption_cannot_combine_commands_or_replay_pending_receipts() {
    assert!(can_combine(Source::Prompt, Action::Literal, true, false));
    assert!(!can_combine(
        Source::Prompt,
        Action::Plain("!exit"),
        true,
        false
    ));
    assert!(!can_combine(
        Source::QuestionAnswer,
        Action::Literal,
        true,
        false
    ));
    assert!(!can_combine(
        Source::DirectEnter,
        Action::Literal,
        false,
        false
    ));
    assert!(!can_combine(
        Source::DirectEnter,
        Action::Literal,
        true,
        true
    ));
}

#[test]
fn ag_only_a_connected_local_interrupt_can_send_follow_ups() {
    let requested = || Interruption {
        requested: true,
        user_interrupted: true,
        disconnected: false,
        cloud: false,
        combine: false,
    };
    assert_eq!(requested().follow_ups(), FollowUps::Send);
    assert_eq!(
        Interruption {
            combine: true,
            ..requested()
        }
        .follow_ups(),
        FollowUps::Combine
    );
    for pending in [
        Interruption {
            requested: false,
            ..requested()
        },
        Interruption {
            user_interrupted: false,
            ..requested()
        },
        Interruption {
            cloud: true,
            ..requested()
        },
        Interruption {
            disconnected: true,
            ..requested()
        },
    ] {
        assert_eq!(pending.follow_ups(), FollowUps::Recover);
    }
}
