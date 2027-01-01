use super::*;

#[test]
fn ag_modal_precedes_queue_and_cloud_allows_only_editing() {
    let mut queue = QueueKeys {
        blocked: false,
        in_room: false,
        disconnected: false,
        overlay: false,
        modal_or_popup: false,
        cloud: false,
        waiting: true,
    };
    assert!(queue.submit_when_idle(false, true));
    assert!(!queue.submit_when_idle(true, true));
    assert!(queue.empty_composer(false, || true, || false));
    queue.cloud = true;
    assert!(!queue.submit_when_idle(false, true));
    assert!(!queue.empty_composer(false, || true, || true));
    assert!(queue.empty_composer(true, || true, || true));
    queue.modal_or_popup = true;
    assert!(!queue.empty_composer(true, || true, || true));
}
