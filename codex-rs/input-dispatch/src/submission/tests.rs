use super::*;

#[derive(Default)]
struct Chat {
    retiring: bool,
    updating: bool,
    local: bool,
    pending_workspace: bool,
    running: bool,
    admitted: bool,
    turn: Option<&'static str>,
}

impl Backend for Chat {
    fn server_retiring(&self) -> bool {
        self.retiring
    }

    fn daemon_updating(&self) -> bool {
        self.updating
    }

    fn queues_locally(&self) -> bool {
        self.local
    }

    fn workspace_pending(&self) -> bool {
        self.pending_workspace
    }

    fn is_user_turn_pending_or_running(&self) -> bool {
        self.running || self.admitted
    }
}

impl Submission for Chat {
    fn is_agent_turn_running(&self) -> bool {
        self.running
    }

    fn is_running_or_admitted(&self) -> bool {
        self.running || self.admitted
    }

    fn handoff_turn_id(&self) -> Option<&str> {
        self.turn
    }
}

#[test]
fn ag_retry_keeps_its_original_target_even_after_another_turn_starts() {
    let chat = Chat {
        retiring: true,
        running: true,
        turn: Some("other"),
        ..Default::default()
    };
    let retry = route(&chat, Source::DirectEnter, Some("successor"));
    assert_eq!(retry, Ok(Route::Steer("successor".into())));
    assert!(retry.is_ok_and(|target| target.restore_when_blocked()));
}

#[test]
fn ag_retiring_server_distinguishes_idle_input_from_steering_and_followups() {
    let mut chat = Chat {
        retiring: true,
        ..Default::default()
    };
    assert_eq!(route(&chat, Source::DirectEnter, None), Ok(Route::Direct));
    chat.admitted = true;
    assert_eq!(route(&chat, Source::DirectEnter, None), Err(MissingTurn));
    chat.turn = Some("admitted");
    assert_eq!(
        route(&chat, Source::DirectEnter, None),
        Ok(Route::Steer("admitted".into()))
    );
    assert_eq!(route(&chat, Source::Prompt, None), Ok(Route::Queue));
    chat.local = true;
    assert_eq!(route(&chat, Source::Prompt, None), Ok(Route::Direct));
}

#[test]
fn ag_running_question_answer_still_waits_for_workspace_verification() {
    let mut chat = Chat {
        updating: true,
        ..Default::default()
    };
    assert!(blocked(&chat, Source::QuestionAnswer));
    chat.running = true;
    assert!(!blocked(&chat, Source::QuestionAnswer));
    assert!(blocked(&chat, Source::DirectEnter));
    chat.pending_workspace = true;
    assert!(blocked(&chat, Source::QuestionAnswer));
}
