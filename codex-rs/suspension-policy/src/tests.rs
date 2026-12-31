use super::*;

#[test]
fn ag_only_idle_children_check_mail_before_closing() {
    assert_eq!(
        IdleUpdateTarget::Child.admit(true, || panic!("active turn must win")),
        Err(IdleUpdateBlocker::ActiveTurn)
    );
    assert_eq!(
        IdleUpdateTarget::Child.admit(false, || true),
        Err(IdleUpdateBlocker::PendingMail)
    );
    assert_eq!(
        IdleUpdateTarget::Child.admit(false, || false),
        Ok(IdleUpdateAction::ShutdownChild)
    );
    let check_later = || panic!("a root must first exclude new children");
    assert_eq!(
        IdleUpdateTarget::Cleanup.admit(false, check_later),
        Ok(IdleUpdateAction::CloseRoot {
            save_results: false
        })
    );
    assert_eq!(
        IdleUpdateTarget::Transfer.admit(false, check_later),
        Ok(IdleUpdateAction::CloseRoot { save_results: true })
    );
}

#[test]
fn ag_only_tracked_reports_without_followups_can_transfer() {
    let report = PendingMail {
        awaits_result_write: true,
        trigger_turn: false,
        has_injected_input: false,
    };
    assert_eq!(saved_result_count([].into_iter(), false), Some(0));
    assert_eq!(saved_result_count([report].into_iter(), false), None);
    assert_eq!(
        saved_result_count([report, report].into_iter(), true),
        Some(2)
    );
    for other in [
        PendingMail {
            trigger_turn: true,
            ..report
        },
        PendingMail {
            has_injected_input: true,
            ..report
        },
        PendingMail {
            awaits_result_write: false,
            ..report
        },
    ] {
        assert_eq!(saved_result_count([report, other].into_iter(), true), None);
    }
}

struct Prompts {
    questions: &'static [u8],
    permissions: &'static [u8],
}

impl PendingPrompts for Prompts {
    type Id = u8;

    fn questions_empty(&self) -> bool {
        self.questions.is_empty()
    }

    fn permissions_empty(&self) -> bool {
        self.permissions.is_empty()
    }

    fn only_question(&self, id: u8) -> bool {
        self.questions == [id]
    }

    fn only_permission(&self, id: u8) -> bool {
        self.permissions == [id]
    }
}

#[test]
fn ag_only_the_paused_prompt_may_remain_registered() {
    let empty = Prompts {
        questions: &[],
        permissions: &[],
    };
    let input = Prompts {
        questions: &[1],
        ..empty
    };
    let permission = Prompts {
        permissions: &[1],
        ..empty
    };
    let both = Prompts {
        questions: &[1],
        permissions: &[1],
    };

    assert!(PausedPrompt::None.matches(&empty));
    assert!(PausedPrompt::Command.matches(&empty));
    assert!(!PausedPrompt::Command.matches(&input));
    assert!(!PausedPrompt::None.matches(&permission));
    assert!(PausedPrompt::Input(1).matches(&input));
    assert!(PausedPrompt::Permissions(1).matches(&permission));
    assert!(!PausedPrompt::Input(2).matches(&input));
    assert!(!PausedPrompt::Permissions(2).matches(&permission));
    assert!(!PausedPrompt::Input(1).matches(&both));
    assert!(!PausedPrompt::Permissions(1).matches(&both));
}
