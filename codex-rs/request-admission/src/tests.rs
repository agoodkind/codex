use super::*;

#[test]
fn ag_opening_a_chat_during_an_update_does_not_admit_a_new_turn() {
    assert_eq!(
        Request::NewChat.classify(|| true),
        Some(Admission {
            gate: Gate::DuringUpdate,
            recheck: false
        })
    );
    assert_eq!(
        Request::StartTurn("new").classify(|| true),
        Some(Admission {
            gate: Gate::Start("new"),
            recheck: true
        })
    );
    assert_eq!(
        Request::Resume("existing").classify(|| true),
        Some(Admission {
            gate: Gate::Resume("existing"),
            recheck: false
        })
    );
}
