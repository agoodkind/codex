use super::*;

#[test]
fn ag_submit_preserves_drafts_before_checking_queued_messages() {
    let mut waiting = Waiting {
        draft: true,
        queued: 1,
        ..Default::default()
    };
    let mut request = SendRequest {
        workspace_pending: true,
        ..Default::default()
    };
    assert_eq!(waiting.send_now(request), Send::QueueDraft);
    request = SendRequest {
        cloud: true,
        ..Default::default()
    };
    assert_eq!(waiting.send_now(request), Send::SubmitDraft);
    waiting.draft = false;
    assert_eq!(waiting.send_now(SendRequest::default()), Send::Drain);
    assert_eq!(
        waiting.send_now(SendRequest {
            steer: true,
            ..Default::default()
        }),
        Send::Drain
    );
    assert_eq!(
        waiting.send_now(SendRequest {
            cloud: true,
            ..Default::default()
        }),
        Send::Cloud
    );
    assert_eq!(
        waiting.send_now(SendRequest {
            interrupt_pending: true,
            cloud: true,
            ..Default::default()
        }),
        Send::WaitForInterrupt
    );
}

#[test]
fn ag_steers_require_delivery_confirmation_before_an_interrupt() {
    let waiting = Waiting {
        queued: 1,
        pending_steers: true,
        ..Default::default()
    };
    assert_eq!(waiting.send_now(SendRequest::default()), Send::WaitForSteer);
    let running = || SendRequest {
        running: true,
        ..Default::default()
    };
    assert_eq!(waiting.send_now(running()), Send::Interrupt);
    let steer = || SendRequest {
        steer: true,
        ..running()
    };
    assert_eq!(waiting.send_now(steer()), Send::Steer);
    assert_eq!(
        waiting.send_now(SendRequest {
            unconfirmed: true,
            ..steer()
        }),
        Send::WaitForReceipt
    );
    assert_eq!(
        waiting.send_now(SendRequest {
            reviewing: true,
            ..running()
        }),
        Send::CancelReviewFirst
    );
    assert_eq!(
        waiting.send_now(SendRequest {
            unconfirmed: true,
            ..running()
        }),
        Send::WaitForReceipt
    );
    assert_eq!(
        waiting.send_now(SendRequest {
            unconfirmed: true,
            needs_review: true,
            ..running()
        }),
        Send::ReviewDelivery
    );
}

#[test]
fn ag_shell_commands_must_return_to_an_empty_composer_alone() {
    let mut waiting = Waiting {
        queued: 1,
        ..Default::default()
    };
    assert!(waiting.can_recall(Action::Shell, false));
    assert!(!waiting.can_recall(Action::Shell, true));
    waiting.pending_steers = true;
    assert!(!waiting.can_recall(Action::Plain("!pwd"), false));
    assert!(waiting.can_recall(Action::Literal, false));
    waiting.pending_steers = false;
    waiting.queued = 2;
    assert!(!waiting.can_recall(Action::Shell, false));
    assert!(waiting.restore_slash_as_text());
}

#[test]
fn ag_recall_skips_answers_and_unconfirmed_steers() {
    assert!(can_withdraw(Source::DirectEnter, false, false, false));
    assert!(!can_withdraw(Source::QuestionAnswer, false, false, false));
    assert!(!can_withdraw(Source::Prompt, true, false, false));
    assert!(!can_withdraw(Source::Prompt, false, true, false));
    assert!(!can_withdraw(Source::Prompt, false, false, true));
    assert!(!awaits_receipt(true, true, false));
    assert!(awaits_receipt(false, true, false));
    assert!(awaits_receipt(false, false, true));
}

#[test]
fn ag_receipts_require_the_selected_writable_daemon() {
    let ready = || ReceiptLookup {
        local: true,
        offline: false,
        selected_backend: true,
        read_only: false,
        daemon_updating: false,
        server_retiring: false,
    };
    assert!(ready().allowed());
    assert!(
        !ReceiptLookup {
            selected_backend: false,
            ..ready()
        }
        .allowed()
    );
    assert!(
        !ReceiptLookup {
            daemon_updating: true,
            ..ready()
        }
        .allowed()
    );
    assert!(
        !ReceiptLookup {
            server_retiring: true,
            ..ready()
        }
        .allowed()
    );
    assert!(
        !ReceiptLookup {
            read_only: true,
            ..ready()
        }
        .allowed()
    );
}
