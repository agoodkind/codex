use super::*;

#[test]
fn ag_reconnect_retry_requires_an_offline_retryable_target() {
    let mut retry = Retry {
        offline: false,
        failed: true,
        recovering: false,
        target: Some(RetryTarget::Overview),
    };
    assert!(!retry.available());
    retry.offline = true;
    assert!(retry.available());
    retry.failed = false;
    assert!(!retry.available());
    retry.recovering = true;
    retry.target = Some(RetryTarget::Conversation { has_chat: false });
    assert!(!retry.available());
    retry.target = Some(RetryTarget::Conversation { has_chat: true });
    assert!(retry.available());
    retry.target = None;
    assert!(!retry.available());
}

#[test]
fn ag_recovery_only_checks_live_chats_on_the_selected_daemon() {
    let local = || Chat {
        live: true,
        archived: false,
        owner: None,
        parent_owned: false,
        temporary: false,
    };
    assert!(local().can_recover(1));
    assert!(
        Chat {
            owner: Some(1),
            ..local()
        }
        .can_recover(1)
    );
    for chat in [
        Chat {
            live: false,
            ..local()
        },
        Chat {
            archived: true,
            ..local()
        },
        Chat {
            owner: Some(2),
            ..local()
        },
        Chat {
            parent_owned: true,
            ..local()
        },
        Chat {
            temporary: true,
            ..local()
        },
    ] {
        assert!(!chat.can_recover(1));
    }
    assert_eq!(recovery_turn(Some("a"), Some("b"), false), Some("a"));
    assert_eq!(recovery_turn(Some("a"), Some("a"), false), None);
    assert_eq!(recovery_turn(Some("a"), None, true), None);
}

#[test]
fn ag_provisional_cleanup_respects_a_new_owner_and_buffered_requests() {
    let channel = |original_store| {
        Some(provisional::Channel {
            compatible_owner: true,
            original_store,
            active: false,
            live: true,
        })
    };
    let replaced = provisional::cleanup(channel(false), false, true, false, true, false);
    assert!(!replaced.discard_buffer);
    assert!(!replaced.unsubscribe);
    let pending = provisional::cleanup(channel(true), true, true, false, true, true);
    assert!(pending.discard_buffer);
    assert!(!pending.unsubscribe);
    let released = provisional::cleanup(channel(true), true, true, false, true, false);
    assert!(released.discard_buffer);
    assert!(released.unsubscribe);
}

#[test]
fn ag_blank_reuse_and_replacement_require_an_idle_source_and_an_active_destination() {
    assert!(!provisional::can_reuse(true, true));
    assert!(!provisional::untouched_page(true, true));
    let replaced = |queued, active| {
        provisional::replaced_blank(Some("source"), false, queued, active, |_| true)
    };
    assert_eq!(replaced(true, true), None);
    assert_eq!(replaced(false, false), None);
    assert_eq!(replaced(false, true), Some("source"));
}

#[test]
fn ag_reconnect_preserves_deferred_launches_and_rejects_stale_forms() {
    let chat = ("local", "chat");
    let other = ("remote", "chat");
    assert_eq!(
        after_timeout(chat, Some(other), None, false),
        Recovery::Ignore
    );
    assert_eq!(
        after_timeout(chat, Some(chat), None, true),
        Recovery::ShowNotice
    );
    assert_eq!(
        after_timeout(chat, Some(chat), None, false),
        Recovery::BeginHandoff
    );
    assert_eq!(
        after_timeout(chat, Some(chat), Some(chat), false),
        Recovery::Continue
    );
    assert!(can_restore_forms(chat, Some(chat), false, false));
    assert!(!can_restore_forms(chat, Some(other), false, false));
    assert!(!can_restore_forms(chat, Some(chat), true, false));
    assert!(!can_restore_forms(chat, Some(chat), false, true));
}

struct Refusal {
    updating: bool,
    writer: bool,
    provider: Option<&'static str>,
}

impl ResumeError for &Refusal {
    type Provider = &'static str;

    fn blocked_by_update(&self) -> bool {
        self.updating
    }
    fn active_writer(&self) -> bool {
        self.writer
    }
    fn provider_error(&self) -> Option<Self::Provider> {
        self.provider
    }
}

#[test]
fn ag_only_local_update_refusals_allow_writer_retries() {
    let mut local = Handoff::new(Some("chat"), None);
    let mut remote = Handoff::new(None, Some("chat"));
    let mut refusal = Refusal {
        updating: false,
        writer: true,
        provider: None,
    };
    let remaining = || Duration::from_secs(9);
    assert_eq!(
        local.on_error(&refusal, remaining),
        Some(ResumeAction::ExternalWriter)
    );
    refusal.updating = true;
    assert_eq!(
        local.on_error(&refusal, remaining),
        Some(ResumeAction::WaitForOwner)
    );
    assert_eq!(remote.on_error(&refusal, remaining), None);
    refusal.updating = false;
    assert_eq!(
        local.on_error(&refusal, remaining),
        Some(ResumeAction::RetryWriter)
    );
    assert_eq!(
        local.on_error(&refusal, || Duration::from_secs(8)),
        Some(ResumeAction::ExternalWriter)
    );
    refusal.writer = false;
    refusal.provider = Some("missing");
    assert_eq!(
        remote.on_error(&refusal, remaining),
        Some(ResumeAction::ReadHistory("missing"))
    );
}

#[test]
fn ag_writer_retry_requires_a_matching_handoff_and_time_for_another_attempt() {
    let chat = ("local", "chat");
    let other = ("other", "chat");
    let mut remote = Handoff::new(None, Some(chat));
    remote.refused_by_update();
    assert!(!remote.retry_writer(Duration::from_secs(120)));
    assert_eq!(remote.timed_out(), None);

    let mut recovery = Handoff::new(Some(chat), Some(other));
    assert!(!recovery.retry_writer(Duration::from_secs(120)));
    assert_eq!(Handoff::new(Some(chat), Some(other)).timed_out(), None);

    recovery.refused_by_update();
    assert!(recovery.retry_writer(Duration::from_secs(9)));
    assert!(!recovery.retry_writer(Duration::from_secs(8)));
    assert_eq!(recovery.timed_out(), Some(chat));
    assert_eq!(Handoff::new(Some(chat), Some(chat)).timed_out(), Some(chat));
}

#[test]
fn ag_owner_change_ends_the_wait_only_for_a_ready_owner() {
    let thread = |id, updating, retiring| OwnerChange::Thread {
        id,
        updating,
        retiring,
    };
    assert!(!thread("other", false, false).ready_for("chat"));
    assert!(!thread("chat", false, true).ready_for("chat"));
    assert!(!thread("chat", true, false).ready_for("chat"));
    assert!(thread("chat", false, false).ready_for("chat"));
    assert!(!OwnerChange::Daemon { updating: true }.ready_for("chat"));
    assert!(OwnerChange::Daemon { updating: false }.ready_for("chat"));
}

#[test]
fn ag_recovery_notice_takes_priority_over_retry_and_update() {
    use crate::OfflineNotice;

    assert_eq!(
        crate::offline_notice(true, || panic!("unexpected retry check"), || true, true),
        OfflineNotice::Recovering
    );
    assert_eq!(
        crate::offline_notice(false, || true, || true, true),
        OfflineNotice::Retry
    );
    assert_eq!(
        crate::offline_notice(false, || false, || true, false),
        OfflineNotice::DaemonUpdate
    );
    assert_eq!(
        crate::offline_notice(false, || false, || true, true),
        OfflineNotice::Failed
    );
}

#[test]
fn ag_cloud_access_rechecks_saved_input_before_releasing_a_send() {
    assert_eq!(
        cloud::access(true, || unreachable!()),
        cloud::Access::SignInRequired
    );
    assert_eq!(cloud::access(false, || false), cloud::Access::Reset);
    assert!(cloud::verify_saved_login(false, true, false));
    assert!(!cloud::cancel_submission(true, false));
    assert_eq!(cloud::selection_target(Some("parent"), true, true), None);
    assert_eq!(cloud::selection_target(Some("task"), false, false), None);
    assert!(!cloud::confirm_selection(false, true));
    assert!(!cloud::confirm_selection(true, false));
    assert!(cloud::confirm_selection(true, true));
    assert!(cloud::needs_preview(false, false, false));
    assert!(!cloud::needs_preview(false, true, false));
}
