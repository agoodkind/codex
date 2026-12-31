use super::*;

#[test]
fn ag_core_start_requires_a_local_start_permit_during_handoff() {
    let decide = |kind, starts| during_update(Some(&Pause::Rolling), false, Some(kind), starts);
    assert_eq!(decide(ChatRequest::Start, None), Decision::Reject);
    assert_eq!(decide(ChatRequest::Start, Some(0)), Decision::Track);
    assert_eq!(decide(ChatRequest::CoreStart, Some(0)), Decision::Reject);
    assert_eq!(decide(ChatRequest::CoreStart, Some(1)), Decision::Track);
    assert_eq!(
        during_update(Some(&Pause::Updating), true, None, None),
        Decision::Admit
    );
    assert_eq!(
        during_update(Some(&Pause::Updating), false, None, None),
        Decision::Reject
    );
}
