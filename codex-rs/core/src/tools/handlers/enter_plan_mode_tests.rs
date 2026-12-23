use super::*;
use crate::session::session::Session;
use crate::session::tests::HeldStepTask;
use crate::session::tests::make_session_and_context_with_rx;
use crate::state::TaskKind;
use crate::tools::context::ToolCallSource;
use crate::turn_diff_tracker::TurnDiffTracker;
use codex_protocol::protocol::EventMsg;
use codex_protocol::request_user_input::RequestUserInputAnswer;
use codex_protocol::request_user_input::RequestUserInputResponse;
use pretty_assertions::assert_eq;
use std::sync::Arc;
use test_case::test_case;
use tokio::sync::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

async fn request(
    session: &Arc<Session>,
    turn: &Arc<TurnContext>,
    id: &str,
) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
    let cancellation_token = CancellationToken::new();
    let step_context = session
        .capture_step_context(Arc::clone(turn), &cancellation_token)
        .await
        .expect("capture the active mode");
    EnterPlanModeHandler
        .handle(ToolInvocation {
            session: Arc::clone(session),
            step_context,
            cancellation_token,
            tracker: Arc::new(Mutex::new(TurnDiffTracker::default())),
            call_id: id.into(),
            tool_name: EnterPlanModeHandler.tool_name(),
            source: ToolCallSource::Direct,
            native_call: None,
            environments: Default::default(),
            payload: ToolPayload::Function {
                arguments: "{}".to_string(),
            },
        })
        .await
}

#[test_case(Some(ENTER), ModeKind::Plan; "approve")]
#[test_case(Some(STAY), ModeKind::Default; "decline")]
#[test_case(None, ModeKind::Default; "skip")]
#[tokio::test]
async fn ag_enter_plan_mode_requires_a_choice_only_after_operator_exit(
    answer: Option<&str>,
    expected: ModeKind,
) {
    let (session, mut turn, events) = make_session_and_context_with_rx().await;
    Arc::get_mut(&mut turn).unwrap().session_source = SessionSource::Cli;
    let finish = Arc::new(Notify::new());
    session
        .spawn_task(
            Arc::clone(&turn),
            Vec::new(),
            HeldStepTask {
                kind: TaskKind::Regular,
                finish: Arc::clone(&finish),
            },
        )
        .await;
    request(&session, &turn, "first")
        .await
        .expect("enter directly");
    assert_eq!(session.collaboration_mode().await.mode, ModeKind::Plan);

    session
        .switch_collaboration_mode(&turn.sub_id, ModeKind::Default, /*agent_step*/ None)
        .await
        .expect("leave Plan mode");
    let reentry = request(&session, &turn, "second");
    tokio::pin!(reentry);
    let question = loop {
        tokio::select! {
            _ = &mut reentry => panic!("reentry did not wait for an answer"),
            event = events.recv() => {
                if let EventMsg::RequestUserInput(question) = event.unwrap().msg {
                    break question;
                }
            }
        }
    };
    assert_eq!(question.call_id, "second");
    assert!(question.is_blocking);
    assert_eq!(session.collaboration_mode().await.mode, ModeKind::Default);
    let reply = RequestUserInputResponse {
        answers: answer
            .into_iter()
            .map(|label| {
                (
                    question.questions[0].id.clone(),
                    RequestUserInputAnswer {
                        answers: vec![label.to_string()],
                    },
                )
            })
            .collect(),
    };
    session
        .answer_question(question.reply_id.unwrap(), reply)
        .await;
    assert_eq!(reentry.await.is_ok(), expected == ModeKind::Plan);
    assert_eq!(session.collaboration_mode().await.mode, expected);
    finish.notify_one();
}
