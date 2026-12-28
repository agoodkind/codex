use assert_matches::assert_matches;
use codex_core::CodexThread;
use codex_core::IdleUpdateBlocker;
use codex_core::IdleUpdateOutcome;
use codex_core::RecoverTurnRequest;
use codex_core::SuspendTurnOutcome;
use codex_core::TurnInputRequest;
use codex_extension_api::ExtensionFuture;
use codex_extension_api::TurnLifecycleContributor;
use codex_extension_api::TurnStartInput;
use codex_extension_api::TurnStopInput;
use codex_features::Feature;
use codex_history::RolloutItem;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use codex_protocol::RequestCountry;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::Op;
use codex_protocol::protocol::ThreadHistoryMode;
use codex_protocol::protocol::ThreadSettingsOverrides;
use codex_protocol::request_user_input::RequestUserInputAnswer;
use codex_protocol::request_user_input::RequestUserInputResponse;
use codex_protocol::user_input::UserInput;
use core_test_support::AnswerPrompt;
use core_test_support::ThreadIdle;
use core_test_support::responses::assert_predecessors;
use core_test_support::responses::ev_assistant_message;
use core_test_support::responses::ev_completed;
use core_test_support::responses::ev_function_call;
use core_test_support::responses::ev_function_call_with_namespace;
use core_test_support::responses::ev_response_created;
use core_test_support::responses::mount_response_handler;
use core_test_support::responses::mount_sse_once;
use core_test_support::responses::mount_sse_sequence;
use core_test_support::responses::sse;
use core_test_support::responses::sse_completed;
use core_test_support::responses::sse_failed;
use core_test_support::responses::sse_response;
use core_test_support::responses::start_mock_server;
use core_test_support::test_codex::TestCodex;
use core_test_support::test_codex::test_codex;
use core_test_support::wait_for_event;
use core_test_support::wait_for_event_match;
use pretty_assertions::assert_eq;
use regex_lite::Regex;
use serde_json::json;
use test_case::test_case;

/// Integration test: spawn a long‑running exec_command tool via a mocked Responses SSE
/// function call, then interrupt the session and expect TurnAborted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_long_running_tool_emits_turn_aborted() {
    let command = "sleep 60";

    let args = json!({
        "cmd": command,
        "yield_time_ms": 60_000
    })
    .to_string();
    let body = sse(vec![
        ev_function_call("call_sleep", "exec_command", &args),
        ev_completed("done"),
    ]);

    let server = start_mock_server().await;
    mount_sse_once(&server, body).await;

    let fixture = test_codex()
        .with_model("gpt-5.4")
        .build(&server)
        .await
        .unwrap();
    let codex = Arc::clone(&fixture.codex);

    // Kick off a turn that triggers the function call.
    codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "start sleep".into(),
            text_elements: Vec::new(),
        }]))
        .await
        .unwrap();

    // Wait until the exec begins to avoid a race, then interrupt.
    wait_for_event(&codex, |ev| matches!(ev, EventMsg::ExecCommandBegin(_))).await;

    codex.submit(Op::Interrupt).await.unwrap();

    // Expect TurnAborted soon after.
    wait_for_event(&codex, |ev| matches!(ev, EventMsg::TurnAborted(_))).await;
    codex.submit(Op::CleanBackgroundTerminals).await.unwrap();
}

// [ag] The old server must accept the answer and save it before the replacement
// makes the next request under the original turn ID.
#[tokio::test]
async fn ag_update_waits_for_question_and_recovers_its_result_once() -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let first = mount_sse_once(
        &server,
        sse(vec![
            ev_response_created("question"),
            ev_function_call(
                "choice",
                "request_user_input",
                &json!({
                    "questions": [{
                        "id": "color",
                        "header": "Color",
                        "question": "Which color?",
                        "options": [
                            {"label": "Blue", "description": "Use blue."},
                            {"label": "Green", "description": "Use green."}
                        ]
                    }]
                })
                .to_string(),
            ),
            ev_completed("question"),
        ]),
    )
    .await;
    let mut builder = test_codex().with_config(|config| {
        config
            .features
            .enable(Feature::DefaultModeRequestUserInput)
            .expect("enable questions");
    });
    let test = builder.build(&server).await?;
    let codex = &test.codex;
    let codex_core::TurnInputSubmission::Started { turn_id, .. } = codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "Choose a color".into(),
            text_elements: Vec::new(),
        }]))
        .await?
    else {
        panic!("expected a started turn");
    };
    let question = wait_for_event_match(codex, |event| match event {
        EventMsg::RequestUserInput(request) => Some(request.clone()),
        _ => None,
    })
    .await;
    assert_eq!(
        codex.suspend_for_update("another-turn").await?,
        SuspendTurnOutcome::NotActive
    );
    let suspension = codex.suspend_for_update(&turn_id);
    tokio::pin!(suspension);
    assert!(futures::poll!(&mut suspension).is_pending());
    assert!(!codex.shutdown_if_idle_for_update().await?);
    assert_eq!(
        codex.suspend_for_update(&turn_id).await?,
        SuspendTurnOutcome::UnsupportedTask
    );
    codex
        .answer_question(
            &question,
            RequestUserInputResponse {
                answers: HashMap::from([(
                    "color".into(),
                    RequestUserInputAnswer {
                        answers: vec!["Blue".into()],
                    },
                )]),
            },
        )
        .await?;
    assert_eq!(
        suspension.await?,
        SuspendTurnOutcome::Suspended {
            turn_id: turn_id.clone()
        }
    );
    assert_eq!(first.requests().len(), 1);
    let rollout = codex.rollout_path().expect("persistent thread");
    test.thread_manager
        .remove_thread(&test.session_configured.thread_id)
        .await
        .expect("unload root");
    let replacement = start_mock_server().await;
    let next = mount_sse_once(
        &replacement,
        sse(vec![
            ev_assistant_message("answer", "I chose blue."),
            ev_completed("final"),
        ]),
    )
    .await;
    let resumed = builder
        .resume(&replacement, Arc::clone(&test.home), rollout)
        .await?;
    let started = resumed
        .codex
        .recover_turn_if_idle(RecoverTurnRequest {
            turn_id: turn_id.clone(),
            thread_settings: Default::default(),
            trace: None,
            prompt_cache_ttl: None,
            cyber_access_program: None,
        })
        .await?;
    assert_eq!(
        started,
        codex_core::StartIfIdleSubmission::Started {
            root_turn_id: turn_id.clone(),
            turn_id: turn_id.clone(),
            user_item_uuid: None,
        }
    );
    let completed = wait_for_event_match(&resumed.codex, |event| match event {
        EventMsg::TurnComplete(event) => Some(event.turn_id.clone()),
        _ => None,
    })
    .await;
    assert_eq!(completed, turn_id);
    let request = next.single_request();
    assert_eq!(request.inputs_of_type("function_call_output").len(), 1);
    assert!(
        request
            .function_call_output("choice")
            .to_string()
            .contains("Blue")
    );
    Ok(())
}

// [ag] Only the third owner may deliver a result for the original call.
#[tokio::test]
async fn ag_live_decision_after_two_updates() -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let requests = mount_sse_sequence(&server, vec![
        sse(vec![
            ev_response_created("question"),
            ev_function_call("choice", "request_user_input", &json!({
                "questions": [{
                    "id": "color", "header": "Color", "question": "Which color?",
                    "options": [{"label":"Blue","description":"Use blue."},{"label":"Green","description":"Use green."}]
                }]
            }).to_string()),
            ev_completed("question")
        ]),
        sse_completed("done")
    ]).await;
    let mut builder = test_codex().with_config(|config| {
        config
            .features
            .enable(Feature::DefaultModeRequestUserInput)
            .expect("enable questions");
        config.request_user_input_blocking_only = true;
    });
    let mut owner = builder.build(&server).await?;
    let codex_core::TurnInputSubmission::Started { turn_id, .. } = owner
        .codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "Choose a color".into(),
            text_elements: Vec::new(),
        }]))
        .await?
    else {
        panic!("expected a started turn")
    };
    let mut original = None;
    for _ in 0..2 {
        let question = wait_for_event_match(&owner.codex, |event| match event {
            EventMsg::RequestUserInput(request) => Some(request.clone()),
            _ => None,
        })
        .await;
        assert_eq!(question.turn_id, turn_id);
        assert_eq!(&question, original.get_or_insert_with(|| question.clone()));
        let reply = owner
            .codex
            .question_reply(&question)
            .await
            .expect("one callback");
        assert!(owner.codex.question_reply(&question).await.is_none());
        let mut snapshot = None;
        let environment = owner
            .codex
            .active_turn_launch_environment(&turn_id)
            .await
            .expect("environment");
        let cancel = tokio_util::sync::CancellationToken::new();
        let paused = tokio::time::timeout(
            Duration::from_secs(15),
            owner.thread_manager.suspend_agent_tree_with_questions(
                &owner.codex,
                &cancel,
                true,
                async |mut members| {
                    snapshot = members.pop().and_then(|(_, question)| question);
                    snapshot.is_some()
                },
            ),
        )
        .await??
        .expect("suspended question");
        assert_eq!(paused.root_turn_id.as_ref(), Some(&turn_id));
        assert!(reply.transferred());
        reply.closed().await;
        let snapshot: codex_core::PendingQuestion =
            serde_json::from_slice(&serde_json::to_vec(&snapshot.expect("private question"))?)?;
        let rollout = owner.codex.rollout_path().expect("rollout");
        owner = builder
            .resume(&server, Arc::clone(&owner.home), rollout)
            .await?;
        let barrier = codex_core::UpdateBarrier::new();
        let started = owner
            .codex
            .recover_turn_for_update(
                RecoverTurnRequest {
                    turn_id: turn_id.clone(),
                    thread_settings: Default::default(),
                    trace: None,
                    prompt_cache_ttl: None,
                    cyber_access_program: None,
                },
                environment,
                &barrier,
            )
            .await?;
        assert_matches!(started, codex_core::StartIfIdleSubmission::Started { .. });
        owner.codex.thread_extension_data().insert(snapshot);
        barrier.commit();
    }
    let question = wait_for_event_match(&owner.codex, |event| match event {
        EventMsg::RequestUserInput(request) => Some(request.clone()),
        _ => None,
    })
    .await;
    assert_eq!(Some(&question), original.as_ref());
    assert_eq!(requests.requests().len(), 1);
    owner
        .codex
        .answer_question(
            &question,
            RequestUserInputResponse {
                answers: HashMap::from([(
                    "color".into(),
                    RequestUserInputAnswer {
                        answers: vec!["Blue".into()],
                    },
                )]),
            },
        )
        .await?;
    wait_for_event(
        &owner.codex,
        |event| matches!(event,EventMsg::TurnComplete(done) if done.turn_id == turn_id),
    )
    .await;
    let requests = requests.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].inputs_of_type("function_call_output").len(), 1);
    assert!(
        requests[1]
            .function_call_output("choice")
            .to_string()
            .contains("Blue")
    );
    Ok(())
}

const CHILD_RESULT: &str = "the original worker found the issue";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ChildHandoff {
    #[default]
    QueuedBeforeSuspend,
    FinishesDuringSuspend,
    ErrorsDuringSuspend,
    WakesIdleRoot,
    WakeReservedBeforeSuspend,
    ParentWriterClosed,
    GrandchildFinishes,
    ParentEvicted,
}

impl ChildHandoff {
    fn has_grandchild(self) -> bool {
        matches!(self, Self::GrandchildFinishes | Self::ParentEvicted)
    }
    fn wakes_root(self) -> bool {
        matches!(self, Self::WakesIdleRoot | Self::WakeReservedBeforeSuspend)
    }
}

#[derive(Default)]
struct ChildCompletionGate {
    scenario: ChildHandoff,
    child: std::sync::OnceLock<String>,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl ChildCompletionGate {
    fn pause_if(&self, selected: bool) -> ExtensionFuture<'_, ()> {
        Box::pin(async move {
            if selected {
                self.entered.notify_one();
                self.release.notified().await;
            }
        })
    }
}

impl TurnLifecycleContributor for ChildCompletionGate {
    fn on_turn_start<'a>(&'a self, input: TurnStartInput<'a>) -> ExtensionFuture<'a, ()> {
        let is_root = input.thread_store.level_id() == input.session_store.level_id();
        self.pause_if(
            is_root
                && self.scenario == ChildHandoff::WakeReservedBeforeSuspend
                && self.child.get().is_some(),
        )
    }

    fn on_turn_stop<'a>(&'a self, input: TurnStopInput<'a>) -> ExtensionFuture<'a, ()> {
        self.pause_if(self.child.get().map(String::as_str) == Some(input.thread_store.level_id()))
    }
}

async fn start_active_tree(
    server: &wiremock::MockServer,
    finishing: Option<&Arc<ChildCompletionGate>>,
    history_mode: ThreadHistoryMode,
) -> anyhow::Result<(TestCodex, String, Arc<CodexThread>, String)> {
    let spawn = |name, message| {
        sse(vec![
            ev_response_created(name),
            ev_function_call_with_namespace(
                name,
                "collaboration",
                "spawn_agent",
                &json!({"message": message, "task_name": name, "fork_turns": "none"}).to_string(),
            ),
            ev_completed(name),
        ])
    };
    mount_sse_once(server, spawn("worker", "keep working until shutdown")).await;
    let wake_root = finishing.is_some_and(|gate| gate.scenario.wakes_root());
    let mut builder = test_codex()
        .with_history_mode(history_mode)
        .with_model("gpt-5.6-sol")
        .with_config(move |config| {
            config.multi_agent_v2.max_concurrent_threads_per_session = 3;
            config
                .features
                .set_enabled(Feature::WakeOnAgentMessages, wake_root)
                .expect("configure root wake");
            config
                .features
                .enable(Feature::Collab)
                .expect("enable collaboration for the suspension test");
            config
                .features
                .enable(Feature::MultiAgentV2)
                .expect("enable multi-agent v2 for the suspension test");
        });
    if let Some(gate) = finishing {
        let mut extensions = codex_extension_api::ExtensionRegistryBuilder::new();
        extensions.turn_lifecycle_contributor(gate.clone());
        extensions.thread_lifecycle_contributor(Arc::new(ThreadIdle));
        builder = builder.with_extensions(Arc::new(extensions.build()));
    }
    let test = builder.build_with_auto_env(server).await?;
    let root_id = test.session_configured.thread_id.to_string();
    let gate = finishing.cloned();
    mount_response_handler(server, move |request| {
        let done = sse_response(sse_completed("done"));
        let Some(gate) = &gate else {
            return done.set_delay(Duration::from_secs(60));
        };
        let metadata = &request.body_json()["client_metadata"];
        let Some(parent) = metadata["x-codex-parent-thread-id"].as_str() else {
            return done;
        };
        if gate.scenario.has_grandchild() && parent == root_id {
            if request.inputs_of_type("function_call_output").is_empty() {
                return sse_response(spawn("leaf", "investigate the leaf"));
            }
            return if gate.scenario == ChildHandoff::GrandchildFinishes {
                done.set_delay(Duration::from_secs(60))
            } else {
                done
            };
        }
        let id = metadata["thread_id"].as_str().expect("child ID");
        gate.child.set(id.to_owned()).expect("one finishing child");
        if gate.scenario == ChildHandoff::ErrorsDuringSuspend {
            return sse_response(sse_failed("child", "insufficient_quota", "quota exceeded"));
        }
        sse_response(sse(vec![
            ev_assistant_message("child", CHILD_RESULT),
            ev_completed("child"),
        ]))
    })
    .await;
    let codex = Arc::clone(&test.codex);
    let mut created_threads = test.thread_manager.subscribe_thread_created();
    let submitted = codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "preserve this exact unfinished turn".into(),
            text_elements: Vec::new(),
        }]))
        .await?;
    let codex_core::TurnInputSubmission::Started { turn_id, .. } = submitted else {
        panic!("expected a started root turn");
    };
    let child_id = tokio::time::timeout(Duration::from_secs(10), created_threads.recv()).await??;
    let descendant = test.thread_manager.get_thread(child_id).await?;
    let child_turn = wait_for_event_match(&descendant, |event| match event {
        EventMsg::TurnStarted(turn) => Some(turn.turn_id.clone()),
        _ => None,
    })
    .await;
    if let Some(gate) = finishing {
        ThreadIdle::wait(&test.codex).await;
        tokio::time::timeout(Duration::from_secs(10), gate.entered.notified()).await?;
    }
    Ok((test, turn_id, descendant, child_turn))
}

/// Suspending a root preserves its unfinished turn and initiates child shutdown. The host
/// separately waits for tree cleanup, including any child writer failure, before recovery.
#[test_case(false; "recovers root after stopping child")]
#[test_case(true; "reports child writer failure separately")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn root_turn_suspension_preserves_unfinished_turn_history(fail_child_writer: bool) {
    let server = start_mock_server().await;
    let (test, turn_id, descendant, _) =
        start_active_tree(&server, /*finishing*/ None, ThreadHistoryMode::Legacy)
            .await
            .expect("start the root and worker");
    let codex = Arc::clone(&test.codex);
    let child_id = descendant.startup_metadata().thread_id;
    if fail_child_writer {
        test.thread_store
            .shutdown_thread(child_id)
            .await
            .expect("close the child writer before shutdown to inject a persistence failure");
    }
    let suspension =
        tokio::time::timeout(Duration::from_secs(10), codex.suspend_turn_and_shutdown())
            .await
            .expect("suspension must not wait for the child turn to finish naturally");
    assert_eq!(
        suspension.expect("suspend the root independently of child cleanup"),
        SuspendTurnOutcome::Suspended {
            turn_id: turn_id.clone(),
        },
    );
    // Observe child termination before requesting the completion handle, so the test proves
    // that root suspension itself initiated child shutdown.
    tokio::time::timeout(Duration::from_secs(10), descendant.wait_until_terminated())
        .await
        .expect("root suspension must initiate child shutdown");
    let shutdown = test
        .thread_manager
        .request_agent_tree_shutdown(test.session_configured.thread_id)
        .await
        .expect("get the tree cleanup completion handle");
    let shutdown_result = tokio::time::timeout(Duration::from_secs(10), shutdown.wait_detailed())
        .await
        .expect("tree cleanup must finish");
    if fail_child_writer {
        let report =
            shutdown_result.expect_err("tree cleanup must report the child writer failure");
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.thread_id == Some(child_id))
        );
        return;
    }
    shutdown_result.expect("finish tree cleanup before handing off the root");
    let child_rollout =
        tokio::fs::read_to_string(descendant.rollout_path().expect("child rollout"))
            .await
            .expect("read closed child writer");
    assert!(child_rollout.lines().any(|line| matches!(
        codex_rollout::parse_rollout_line(line)
            .expect("parse child rollout")
            .item,
        RolloutItem::EventMsg { event: EventMsg::TurnAborted(_), .. }
    )));
    let rollout_path = codex.rollout_path().expect("rollout path");
    let rollout = tokio::fs::read_to_string(&rollout_path)
        .await
        .expect("read durable rollout");
    let items = rollout
        .lines()
        .map(|line| {
            codex_rollout::parse_rollout_line(line)
                .expect("parse durable rollout")
                .item
        })
        .collect::<Vec<_>>();
    assert!(items.iter().all(|item| !matches!(
        item,
        RolloutItem::EventMsg {
            event: EventMsg::TurnAborted(_) | EventMsg::TurnComplete(_),
            ..
        }
    )));
    test.thread_manager
        .remove_thread(&test.session_configured.thread_id)
        .await
        .expect("unload the suspended root");
    let recovery_server = start_mock_server().await;
    mount_sse_once(
        &recovery_server,
        sse(vec![
            ev_response_created("recovered_response"),
            ev_completed("recovered_response"),
        ]),
    )
    .await;
    let resumed = test_codex()
        .with_model("gpt-5.4")
        .resume(&recovery_server, Arc::clone(&test.home), rollout_path)
        .await
        .expect("resume the suspended root on a replacement runtime");

    assert_eq!(
        resumed
            .codex
            .recover_turn_if_idle(codex_core::RecoverTurnRequest {
                turn_id: turn_id.clone(),
                thread_settings: Default::default(),
                trace: None,
                prompt_cache_ttl: None,
                cyber_access_program: None,
            })
            .await
            .expect("recover the unfinished turn"),
        codex_core::StartIfIdleSubmission::Started {
            user_item_uuid: None,
            root_turn_id: turn_id.clone(),
            turn_id: turn_id.clone()
        },
    );
    let completed = wait_for_event(&resumed.codex, |event| {
        matches!(event, EventMsg::TurnComplete(_))
    })
    .await;
    let EventMsg::TurnComplete(completed) = completed else {
        unreachable!("wait_for_event returned unexpected event");
    };
    assert_eq!(completed.turn_id, turn_id);
    assert_eq!(
        resumed.thread_manager.list_thread_ids().await,
        vec![resumed.session_configured.thread_id],
        "root recovery must not automatically restart the interrupted child"
    );
}

fn child_reports(history: &[RolloutItem], sender: &str) -> Vec<String> {
    history
        .iter()
        .filter_map(|entry| match entry {
            RolloutItem::ResponseItem(item) => match &item.item {
                ResponseItem::AgentMessage {
                    author, content, ..
                } if author == sender => {
                    codex_protocol::models::plaintext_agent_message_content(content)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

// [ag] Hold each model step after its real tool runs and before Core saves its result.
struct StepGate(
    tokio::sync::mpsc::UnboundedSender<(String, String, tokio::sync::oneshot::Sender<()>)>,
);

impl codex_extension_api::ToolLifecycleContributor for StepGate {
    fn on_tool_finish<'a>(
        &'a self,
        input: codex_extension_api::ToolFinishInput<'a>,
    ) -> codex_extension_api::ToolLifecycleFuture<'a> {
        Box::pin(async move {
            if matches!(input.tool_name.name.as_str(), "list_agents" | "update_plan") {
                let (release, wait) = tokio::sync::oneshot::channel();
                self.0
                    .send((
                        input.thread_store.level_id().to_owned(),
                        input.turn_id.to_owned(),
                        release,
                    ))
                    .expect("test should receive the completed tool");
                let _ = wait.await;
            }
        })
    }
}

// [ag] A recovered turn uses the sender's snapshot. A new turn selects current exports.
#[test_case(false; "persistent chat")]
#[test_case(true; "temporary chat")]
#[tokio::test]
async fn ag_live_update_resumes_original_environment(ephemeral: bool) -> anyhow::Result<()> {
    use codex_protocol::launch_environment::EnvironmentSnapshot;

    let server = start_mock_server().await;
    let (sender, mut steps) = tokio::sync::mpsc::unbounded_channel();
    let mut extensions = codex_extension_api::ExtensionRegistryBuilder::new();
    extensions.tool_lifecycle_contributor(Arc::new(StepGate(sender)));
    extensions.thread_lifecycle_contributor(Arc::new(ThreadIdle));
    let extensions = Arc::new(extensions.build());
    let builder = || {
        test_codex()
            .with_extensions(Arc::clone(&extensions))
            .with_model("gpt-5.6-sol")
            .with_config(move |config| {
                config.ephemeral = ephemeral;
                config
                    .features
                    .enable(Feature::Collab)
                    .expect("enable collaboration");
                config
                    .features
                    .enable(Feature::MultiAgentV2)
                    .expect("enable V2");
            })
    };
    let list = |id| {
        sse(vec![
            ev_response_created(id),
            ev_function_call_with_namespace(id, "collaboration", "list_agents", "{}"),
            ev_completed(id),
        ])
    };
    mount_sse_once(&server, list("source")).await;
    let source = builder().build_with_auto_env(&server).await?;
    let input = || {
        TurnInputRequest::user_input(vec![UserInput::Text {
            text: "List workers".into(),
            text_elements: Vec::new(),
        }])
    };
    source.codex.start_or_steer_turn(input()).await?;
    let (_, turn_id, release) = tokio::time::timeout(Duration::from_secs(10), steps.recv())
        .await?
        .expect("started turn");
    let token = tokio_util::sync::CancellationToken::new();
    let mut checkpoint = None;
    let saved = {
        let update = source.thread_manager.suspend_agent_tree_for_update(&source.codex, &token, async |_| {
            if ephemeral {
                let history = source.codex.ephemeral_history_for_update().await.expect("temporary checkpoint");
                assert!(history.iter().any(|item| matches!(item.event_msg(), Some(EventMsg::TurnStarted(event)) if event.turn_id == turn_id)));
                checkpoint = Some(serde_json::to_vec(&history).expect("encode private checkpoint"));
            }
            true
        });
        tokio::pin!(update);
        assert!(futures::poll!(update.as_mut()).is_pending());
        release.send(()).expect("allow source tool result");
        update.await?.expect("suspended tree")
    };
    assert_eq!(saved.root_turn_id.as_ref(), Some(&turn_id));

    let replacement = start_mock_server().await;
    let requests = mount_sse_sequence(
        &replacement,
        vec![
            list("recovered"),
            sse_completed("done"),
            list("later"),
            sse_completed("complete"),
        ],
    )
    .await;
    let (target, thread) = if let Some(bytes) = checkpoint {
        let target = builder().build_with_auto_env(&replacement).await?;
        let mut options = target.start_thread_options().await;
        options.initial_history =
            codex_history::InitialHistory::Resumed(codex_history::ResumedHistory {
                history_revision: None,
                conversation_id: source.session_configured.thread_id,
                rollout_path: None,
                history: Arc::new(serde_json::from_slice(&bytes)?),
            });
        let restored = target.thread_manager.start_thread(options).await?;
        assert_eq!(restored.thread_id, source.session_configured.thread_id);
        assert_eq!(
            restored.thread.startup_metadata().session_id,
            source.codex.startup_metadata().session_id
        );
        assert!(restored.thread.rollout_path().is_none());
        assert!(source.codex.rollout_path().is_none());
        (target, restored.thread)
    } else {
        let target = builder()
            .restart_with_auto_env(&replacement, &source)
            .await?;
        let thread = Arc::clone(&target.codex);
        (target, thread)
    };
    let marker = "CODEX_TEST_LIVE_TURN";
    let snapshot =
        EnvironmentSnapshot::from_vars(HashMap::from([(marker.into(), "original".into())]));
    let request = || RecoverTurnRequest {
        turn_id: turn_id.clone(),
        thread_settings: Default::default(),
        trace: None,
        prompt_cache_ttl: None,
        cyber_access_program: None,
    };
    let abandoned = codex_core::UpdateBarrier::new();
    assert_matches!(
        thread
            .recover_turn_for_update(request(), snapshot.clone(), &abandoned)
            .await?,
        codex_core::StartIfIdleSubmission::Started { .. }
    );
    abandoned.abort().await;
    assert!(!thread.has_active_turn().await);
    assert!(requests.requests().is_empty());
    let barrier = codex_core::UpdateBarrier::new();
    assert_matches!(
        thread
            .recover_turn_for_update(request(), snapshot, &barrier)
            .await?,
        codex_core::StartIfIdleSubmission::Started { .. }
    );
    assert!(requests.requests().is_empty());
    barrier.commit();
    for recovered in [true, false] {
        if !recovered {
            thread.start_or_steer_turn(input()).await?;
        }
        let (_, current, release) = tokio::time::timeout(Duration::from_secs(10), steps.recv())
            .await?
            .expect("next tool call");
        let environment = thread
            .active_turn_launch_environment(&current)
            .await
            .expect("current exports");
        assert_eq!(turn_id == current, recovered);
        assert_eq!(environment.vars().contains_key(marker), recovered);
        release.send(()).expect("finish tool");
        ThreadIdle::wait(&thread).await;
    }
    assert_eq!(thread.config_snapshot().await.ephemeral, ephemeral);
    assert!(
        target
            .thread_manager
            .get_thread(source.session_configured.thread_id)
            .await
            .is_ok()
    );
    let requests = requests.requests();
    assert_eq!(requests[0].inputs_of_type("function_call_output").len(), 1);
    Ok(())
}

// [ag] Legacy agents use their persisted thread IDs instead of V2 paths.
#[tokio::test]
async fn ag_live_update_restores_legacy_child() -> anyhow::Result<()> {
    use codex_protocol::protocol::MultiAgentVersion;
    let server = start_mock_server().await;
    let (sender, mut steps) = tokio::sync::mpsc::unbounded_channel();
    let mut extensions = codex_extension_api::ExtensionRegistryBuilder::new();
    extensions.tool_lifecycle_contributor(Arc::new(StepGate(sender)));
    let extensions = Arc::new(extensions.build());
    let builder = || {
        test_codex()
            .with_extensions(Arc::clone(&extensions))
            .with_model_info_override("gpt-5.5", |model| {
                model.multi_agent_version = Some(MultiAgentVersion::V1);
            })
            .with_config(|config| {
                config
                    .features
                    .enable(Feature::Collab)
                    .expect("enable collaboration");
                config
                    .features
                    .set_enabled(Feature::MultiAgentV2, false)
                    .expect("enable V1");
                config.update_plan_enabled = true;
            })
    };
    let source = builder().build_with_auto_env(&server).await?;
    mount_sse_once(
        &server,
        sse(vec![
            ev_response_created("spawn"),
            ev_function_call_with_namespace(
                "worker",
                "multi_agent_v1",
                "spawn_agent",
                &json!({"message":"Check the file"}).to_string(),
            ),
            ev_completed("spawn"),
        ]),
    )
    .await;
    mount_response_handler(&server, |request| {
        let metadata = request.body_json();
        let id = metadata["client_metadata"]["thread_id"]
            .as_str()
            .expect("thread id");
        sse_response(sse(vec![
            ev_response_created("step"),
            ev_function_call(
                id,
                "update_plan",
                &json!({"plan":[{"step":"Check the file","status":"in_progress"}]}).to_string(),
            ),
            ev_completed("step"),
        ]))
    })
    .await;
    let root_id = source.session_configured.thread_id;
    source
        .codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "Inspect the file".into(),
            text_elements: Vec::new(),
        }]))
        .await?;
    let mut gates = Vec::new();
    let mut turns = HashMap::new();
    for _ in 0..2 {
        let (id, turn, release) = tokio::time::timeout(Duration::from_secs(10), steps.recv())
            .await?
            .expect("running legacy turn");
        assert!(
            turns
                .insert(codex_protocol::ThreadId::from_string(&id)?, turn)
                .is_none()
        );
        gates.push(release);
    }
    assert_eq!(
        source.codex.multi_agent_version(),
        Some(MultiAgentVersion::V1)
    );
    let cancel = tokio_util::sync::CancellationToken::new();
    let update =
        source
            .thread_manager
            .suspend_agent_tree_for_update(&source.codex, &cancel, async |ids| ids.len() == 2);
    tokio::pin!(update);
    assert!(futures::poll!(update.as_mut()).is_pending());
    for gate in gates {
        gate.send(()).expect("finish legacy tool");
    }
    let tree = tokio::time::timeout(Duration::from_secs(10), update)
        .await??
        .expect("suspended legacy tree");
    assert_eq!(tree.root_turn_id, turns.remove(&root_id));
    assert_eq!(tree.child_turns, turns);
    let (&child_id, _) = turns.iter().next().expect("original child");
    let target_server = start_mock_server().await;
    let target = builder()
        .restart_with_auto_env(&target_server, &source)
        .await?;
    let child = target
        .thread_manager
        .load_update_agent(&target.codex, child_id)
        .await?;
    assert_eq!(child.thread.agent_tree_id(), target.codex.agent_tree_id());
    assert_eq!(child.thread.startup_metadata().thread_id, child_id);
    assert_eq!(
        child.thread.session_source().parent_thread_id(),
        Some(root_id)
    );
    assert!(!child.thread.has_active_turn().await);
    Ok(())
}

#[test_case(true, false, &[false, true]; "live siblings and a nested agent")]
#[test_case(false, false, &[false, true]; "finished children with unread errors")]
#[test_case(true, true, &[false, true]; "temporary siblings and a nested agent")]
#[test_case(false, true, &[false, true]; "temporary children after a declined transfer")]
#[test_case(false, true, &[true]; "temporary children with unread errors")]
#[tokio::test]
async fn ag_live_update_retries_the_same_tree(
    live: bool,
    temporary: bool,
    attempts: &[bool],
) -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let (sender, mut steps) = tokio::sync::mpsc::unbounded_channel();
    let mut extensions = codex_extension_api::ExtensionRegistryBuilder::new();
    extensions.tool_lifecycle_contributor(Arc::new(StepGate(sender)));
    extensions.thread_lifecycle_contributor(Arc::new(ThreadIdle));
    let source = test_codex()
        .with_extensions(Arc::new(extensions.build()))
        .with_model("gpt-5.6-sol")
        .with_config(move |config| {
            config.ephemeral = temporary;
            config.multi_agent_v2.max_concurrent_threads_per_session = 5;
            config
                .features
                .enable(Feature::Collab)
                .expect("enable collaboration");
            config
                .features
                .enable(Feature::MultiAgentV2)
                .expect("enable V2");
            config
                .features
                .set_enabled(Feature::WakeOnAgentMessages, false)
                .expect("leave results unread");
        })
        .build_with_auto_env(&server)
        .await?;
    let spawn = |name: &str| {
        ev_function_call_with_namespace(
            name,
            "collaboration",
            "spawn_agent",
            &json!({
                "message": name, "task_name": name, "fork_turns": "none"
            })
            .to_string(),
        )
    };
    let mut initial = vec![ev_response_created("start"), spawn("alpha"), spawn("beta")];
    if !live {
        initial.push(spawn("gamma"));
    }
    initial.push(ev_completed("start"));
    mount_sse_once(&server, sse(initial)).await;
    let root_id = source.session_configured.thread_id;
    let requests = std::sync::atomic::AtomicUsize::new(0);
    let spawned_leaf = std::sync::atomic::AtomicBool::new(false);
    mount_response_handler(&server, move |request| {
        let body = request.body_json();
        let parent = body["client_metadata"]["x-codex-parent-thread-id"].as_str();
        if parent.is_some() && !live {
            return sse_response(sse_failed("child", "insufficient_quota", "quota exceeded"));
        }
        if parent == Some(root_id.to_string().as_str())
            && request.inputs_of_type("function_call_output").is_empty()
            && !spawned_leaf.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return sse_response(sse(vec![
                ev_response_created("nested"),
                spawn("leaf"),
                ev_completed("nested"),
            ]));
        }
        let index = requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("list-{index}");
        sse_response(sse(vec![
            ev_response_created(&id),
            ev_function_call_with_namespace(&id, "collaboration", "list_agents", "{}"),
            ev_completed(&id),
        ]))
    })
    .await;
    let manager = &source.thread_manager;
    let mut created = manager.subscribe_thread_created();
    let codex_core::TurnInputSubmission::Started { turn_id, .. } = source
        .codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "test parent".into(),
            text_elements: Vec::new(),
        }]))
        .await?
    else {
        panic!("expected a running root");
    };
    for _ in 0..3 {
        let child = tokio::time::timeout(Duration::from_secs(10), created.recv())
            .await
            .expect("worker creation")?;
        if !live {
            ThreadIdle::wait(&*manager.get_thread(child).await?).await;
        }
    }
    let mut expected = codex_core::SuspendedAgentTree {
        root_turn_id: Some(turn_id.clone()),
        ..Default::default()
    };
    let mut histories = HashMap::new();
    for &allow in attempts {
        let mut releases = Vec::new();
        let count = if live { 4 } else { 1 };
        for _ in 0..count {
            let (id, turn, release) = tokio::time::timeout(Duration::from_secs(10), steps.recv())
                .await
                .expect("worker step")
                .expect("tool result");
            let id = codex_protocol::ThreadId::from_string(&id)?;
            if id == root_id {
                assert_eq!(turn, turn_id);
            } else if !allow {
                assert_eq!(expected.child_turns.insert(id, turn), None);
            } else {
                assert_eq!(expected.child_turns.get(&id), Some(&turn));
            }
            releases.push(release);
        }
        let cancel = tokio_util::sync::CancellationToken::new();
        let update = manager.suspend_agent_tree_for_update(&source.codex, &cancel, async |ids| {
            assert_eq!(ids.len(), 4);
            if temporary {
                for id in ids {
                    let thread = manager.get_thread(id).await.expect("temporary thread");
                    assert!(thread.rollout_path().is_none());
                    let items = thread
                        .ephemeral_history_for_update()
                        .await
                        .expect("temporary history");
                    let bytes = serde_json::to_vec(&items).expect("serialize history");
                    histories.insert(
                        id,
                        serde_json::from_slice::<Vec<RolloutItem>>(&bytes)
                            .expect("restore history"),
                    );
                }
            }
            allow
        });
        tokio::pin!(update);
        assert!(futures::poll!(update.as_mut()).is_pending());
        for release in releases {
            release
                .send(())
                .expect("tool must finish on its current host");
        }
        let outcome = tokio::time::timeout(Duration::from_secs(10), update).await??;
        if allow {
            assert_eq!(outcome.as_ref(), Some(&expected));
        } else {
            assert_eq!(outcome, None);
        }
    }
    if temporary {
        let target_server = start_mock_server().await;
        let target = test_codex()
            .with_config(|config| config.ephemeral = true)
            .build_with_auto_env(&target_server)
            .await?;
        let mut options = source.start_thread_options().await;
        options.initial_history =
            codex_history::InitialHistory::Resumed(codex_history::ResumedHistory {
                history_revision: None,
                conversation_id: root_id,
                rollout_path: None,
                history: Arc::new(histories.remove(&root_id).expect("root history")),
            });
        let root = target.thread_manager.start_thread(options).await?.thread;
        assert!(root.rollout_path().is_none());
        let mut children = histories.into_iter().collect::<Vec<_>>();
        children.sort_by_key(|(_, items)| match &items[0] {
            RolloutItem::SessionMeta(line) => line.meta.parent_thread_id != Some(root_id),
            _ => panic!("missing agent metadata"),
        });
        for (id, history) in children {
            let child = target
                .thread_manager
                .load_temporary_update_agent(
                    &root,
                    id,
                    Arc::new(history),
                    source.config.developer_instructions.clone(),
                )
                .await?
                .thread;
            assert!(child.rollout_path().is_none());
            assert_eq!(child.agent_tree_id(), root.agent_tree_id());
            assert!(!child.has_active_turn().await);
            if !live {
                assert_matches!(
                    child.agent_status().await,
                    codex_protocol::protocol::AgentStatus::Errored(_)
                );
            }
        }
        if !live {
            let history = root.live_fork_history().await;
            let RolloutItem::Compacted(checkpoint) = &history[0] else {
                panic!("missing checkpoint")
            };
            let reports: Vec<RolloutItem> = checkpoint
                .replacement_history
                .clone()
                .expect("model history")
                .into_iter()
                .map(RolloutItem::ResponseItem)
                .collect();
            for name in ["alpha", "beta", "gamma"] {
                assert_eq!(child_reports(&reports, &format!("/root/{name}")).len(), 1);
            }
        }
    } else if !live {
        let (history, _, _) = codex_rollout::RolloutRecorder::load_rollout_items(
            &source.codex.rollout_path().expect("parent history"),
        )
        .await?;
        for name in ["alpha", "beta", "gamma"] {
            assert_eq!(child_reports(&history, &format!("/root/{name}")).len(), 1);
        }
    }
    Ok(())
}

// [ag] The child can finish before or after the updater unloads its parent.
#[test_case(true; "parent already evicted")]
#[test_case(false; "parent still loaded")]
#[tokio::test]
async fn ag_idle_update_saves_grandchild_result(evict_first: bool) -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let gate = Arc::new(ChildCompletionGate {
        scenario: ChildHandoff::ParentEvicted,
        ..Default::default()
    });
    let (source, _, worker, _) = Box::pin(start_active_tree(
        &server,
        Some(&gate),
        ThreadHistoryMode::Legacy,
    ))
    .await?;
    ThreadIdle::wait(&worker).await;
    let leaf_id = codex_protocol::ThreadId::from_string(gate.child.get().expect("leaf ID"))?;
    let leaf = source.thread_manager.get_thread(leaf_id).await?;
    let evict = |thread| source.thread_manager.try_evict_v2_thread_for_update(thread);
    let evicted = Some(codex_core::ThreadEvictionOutcome::Evicted);
    if evict_first {
        assert_eq!(evict(Arc::clone(&worker)).await?, evicted);
    }
    gate.release.notify_one();
    ThreadIdle::wait(&leaf).await;
    assert_eq!(evict(leaf).await?, evicted);
    if !evict_first {
        assert_eq!(evict(Arc::clone(&worker)).await?, evicted);
    }
    assert!(!source.codex.shutdown_if_idle_for_update().await?);
    assert_eq!(
        source.codex.release_idle_for_update().await?,
        IdleUpdateOutcome::Released {
            wake_root_after: None
        }
    );
    let (history, _, _) = codex_rollout::RolloutRecorder::load_rollout_items(
        &worker.rollout_path().expect("evicted parent history"),
    )
    .await?;
    let results = child_reports(&history, "/root/worker/leaf");
    assert_eq!(results.len(), 1);
    assert!(results[0].contains(CHILD_RESULT));
    Ok(())
}

// [ag] An idle parent can receive its child's error after its own turn ends.
#[test_case(false; "saves the result before the next turn")]
#[test_case(true; "refuses transfer if persistence fails")]
#[tokio::test]
async fn ag_idle_update_preserves_late_child_error(close_writer: bool) -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let gate = Arc::new(ChildCompletionGate {
        scenario: ChildHandoff::ErrorsDuringSuspend,
        ..Default::default()
    });
    let history_mode = if close_writer {
        ThreadHistoryMode::Paginated
    } else {
        ThreadHistoryMode::Legacy
    };
    let (source, _, worker, _) =
        Box::pin(start_active_tree(&server, Some(&gate), history_mode)).await?;
    assert_eq!(
        source.codex.release_idle_for_update().await?,
        IdleUpdateOutcome::Deferred(IdleUpdateBlocker::ActiveChild)
    );
    gate.release.notify_one();
    ThreadIdle::wait(&worker).await;
    assert!(worker.shutdown_if_idle_for_update().await?);
    assert!(!source.codex.shutdown_if_idle_for_update().await?);
    if close_writer {
        source
            .thread_store
            .shutdown_thread(source.session_configured.thread_id)
            .await?;
        assert!(source.codex.release_idle_for_update().await.is_err());
        return Ok(());
    }
    assert_eq!(
        source.codex.release_idle_for_update().await?,
        IdleUpdateOutcome::Released {
            wake_root_after: None
        }
    );
    let (history, _, _) = codex_rollout::RolloutRecorder::load_rollout_items(
        &source.codex.rollout_path().expect("closed parent writer"),
    )
    .await?;
    let messages = child_reports(&history, "/root/worker");
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("Agent errored:"));

    let successor = start_mock_server().await;
    let response = mount_sse_once(&successor, sse_completed("received")).await;
    let resumed = test_codex()
        .with_model("gpt-5.6-sol")
        .with_history_mode(history_mode)
        .with_config(|config| {
            config
                .features
                .enable(Feature::MultiAgentV2)
                .expect("enable V2");
        })
        .restart_with_auto_env(&successor, &source)
        .await?;
    resumed
        .codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "Continue".into(),
            text_elements: Vec::new(),
        }]))
        .await?;
    wait_for_event(&resumed.codex, |event| {
        matches!(event, EventMsg::TurnComplete(_))
    })
    .await;
    let request = response.single_request();
    let reports = request
        .inputs_of_type("agent_message")
        .into_iter()
        .filter(|item| item["author"] == "/root/worker")
        .collect::<Vec<_>>();
    assert_eq!(reports.len(), 1);
    assert!(reports[0]["content"].to_string().contains("Agent errored:"));
    Ok(())
}

#[test_case(ChildHandoff::QueuedBeforeSuspend; "result already queued")]
#[test_case(ChildHandoff::FinishesDuringSuspend; "result arrives during suspend")]
#[test_case(ChildHandoff::ErrorsDuringSuspend; "error arrives during suspend")]
#[test_case(ChildHandoff::WakesIdleRoot; "result wakes idle root")]
#[test_case(ChildHandoff::WakeReservedBeforeSuspend; "fence wins before wake registration")]
#[test_case(ChildHandoff::ParentWriterClosed; "parent cannot save result")]
#[test_case(ChildHandoff::GrandchildFinishes; "unfinished parent")]
#[test_case(ChildHandoff::ParentEvicted; "evicted idle parent")]
#[tokio::test]
async fn graceful_suspend_preserves_a_finishing_child_result(
    scenario: ChildHandoff,
) -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let gate = Arc::new(ChildCompletionGate {
        scenario,
        ..Default::default()
    });
    let mode = if scenario.wakes_root() || scenario.has_grandchild() {
        ThreadHistoryMode::Legacy
    } else {
        ThreadHistoryMode::Paginated
    };
    let (source, root_turn, worker, worker_turn) =
        start_active_tree(&server, Some(&gate), mode).await?;
    let worker_id = worker.startup_metadata().thread_id;
    match scenario {
        ChildHandoff::QueuedBeforeSuspend => {
            gate.release.notify_one();
            ThreadIdle::wait(&worker).await;
        }
        ChildHandoff::WakeReservedBeforeSuspend => {
            gate.release.notify_one();
            gate.entered.notified().await;
        }
        ChildHandoff::ParentEvicted => {
            ThreadIdle::wait(&worker).await;
            assert_eq!(
                source
                    .thread_manager
                    .try_evict_v2_thread(Arc::clone(&worker))
                    .await?,
                codex_core::ThreadEvictionOutcome::Evicted
            );
        }
        ChildHandoff::ParentWriterClosed => {
            source
                .thread_store
                .shutdown_thread(source.session_configured.thread_id)
                .await?;
        }
        _ => {}
    }
    let drain = source.thread_manager.suspend_agent_tree(&source.codex);
    tokio::pin!(drain);
    if scenario != ChildHandoff::QueuedBeforeSuspend {
        assert!(futures::poll!(drain.as_mut()).is_pending());
        gate.release.notify_one();
    }
    let outcome = tokio::time::timeout(Duration::from_secs(10), drain).await?;
    if scenario == ChildHandoff::ParentWriterClosed {
        assert!(outcome.is_err(), "the result could not be saved");
        return Ok(());
    }
    let tree = outcome?.expect("durable root");
    let child_turns = if scenario == ChildHandoff::GrandchildFinishes {
        HashMap::from([(worker_id, worker_turn.clone())])
    } else {
        HashMap::new()
    };
    assert_eq!(
        tree,
        codex_core::SuspendedAgentTree {
            root_turn_id: None,
            wake_root_after: scenario.wakes_root().then(|| root_turn.clone()),
            child_turns,
        }
    );
    let (parent, sender) = if scenario.has_grandchild() {
        (&worker, "/root/worker/leaf")
    } else {
        (&source.codex, "/root/worker")
    };
    let (history, _, _) = codex_rollout::RolloutRecorder::load_rollout_items(
        &parent.rollout_path().expect("closed parent writer"),
    )
    .await?;
    let messages = child_reports(&history, sender);
    let [result] = messages.as_slice() else {
        panic!("expected one result, got {messages:?}")
    };
    let payload = if scenario == ChildHandoff::ErrorsDuringSuspend {
        "Agent errored:"
    } else {
        CHILD_RESULT
    };
    assert!(result.contains(payload), "{result}");

    if !scenario.wakes_root() && !scenario.has_grandchild() {
        return Ok(());
    }
    let server = start_mock_server().await;
    let response = mount_sse_once(&server, sse(vec![ev_completed("received")])).await;
    let germany = RequestCountry::from_iso_code("DE")?;
    let initial_country = if scenario == ChildHandoff::GrandchildFinishes {
        germany.clone()
    } else {
        RequestCountry::default()
    };
    let replacement = test_codex()
        .with_model("gpt-5.6-sol")
        .with_config(|config| {
            config.model_provider.include_internal_metadata = true;
            config.multi_agent_v2.max_concurrent_threads_per_session = 2;
            config
                .features
                .enable(Feature::MultiAgentV2)
                .expect("enable V2");
        })
        .restart_with_auto_env(&server, &source)
        .await?;
    let root = replacement.codex.clone();
    if !initial_country.is_omitted() {
        root.update_thread_settings(ThreadSettingsOverrides {
            request_country: Some(initial_country.clone()),
            ..Default::default()
        })
        .await?;
    }
    assert_eq!(
        root.config_snapshot().await.request_country,
        initial_country
    );
    if scenario == ChildHandoff::ParentEvicted {
        root.update_thread_settings(ThreadSettingsOverrides {
            request_country: Some(germany.clone()),
            ..Default::default()
        })
        .await?;
        // The cold worker has one child slot. Load the grandchild through its real
        // parent and release the parent's slot before admitting the grandchild.
        let leaf_id =
            codex_protocol::ThreadId::from_string(gate.child.get().expect("finishing leaf ID"))?;
        let unrelated = replacement
            .thread_manager
            .start_thread(replacement.start_thread_options().await)
            .await?;
        assert!(
            replacement
                .thread_manager
                .load_suspended_agent(&root, unrelated.thread_id)
                .await
                .is_err()
        );
        let leaf = replacement
            .thread_manager
            .load_suspended_agent(&root, leaf_id)
            .await?;
        assert_eq!(
            leaf.thread.session_source().parent_thread_id(),
            Some(worker_id)
        );
        assert_eq!(root.config_snapshot().await.request_country, germany);
        assert_eq!(leaf.thread.config_snapshot().await.request_country, germany);
        assert!(
            replacement
                .thread_manager
                .get_thread(worker_id)
                .await
                .is_err()
        );
        return Ok(());
    }
    let parent = if scenario == ChildHandoff::GrandchildFinishes {
        root.update_thread_settings(ThreadSettingsOverrides {
            request_country: Some(RequestCountry::default()),
            ..Default::default()
        })
        .await?;
        let loaded = replacement
            .thread_manager
            .load_suspended_agent(&root, worker_id)
            .await?;
        assert_eq!(
            loaded.thread.config_snapshot().await.request_country,
            RequestCountry::default()
        );
        assert_matches!(loaded.thread.recover_turn_if_idle(RecoverTurnRequest { turn_id: worker_turn.clone(), thread_settings: Default::default(), trace: None, prompt_cache_ttl: None, cyber_access_program: None }).await?,
            codex_core::StartIfIdleSubmission::Started { turn_id, .. } if turn_id == worker_turn);
        Arc::clone(&loaded.thread)
    } else {
        assert_eq!(
            history
                .iter()
                .filter(|item| matches!(
                    item,
                    RolloutItem::EventMsg {
                        event: EventMsg::TurnStarted(_),
                        ..
                    }
                ))
                .count(),
            1
        );
        assert_matches!(root.continue_turn_if_idle(TurnInputRequest::user_input(vec![]), root_turn.clone()).await?,
            codex_core::TurnInputSubmission::Started { turn_id, .. } if turn_id != root_turn);
        root
    };
    wait_for_event(&parent, |event| matches!(event, EventMsg::TurnComplete(_))).await;
    let request = response.single_request();
    assert_predecessors(&request.body_json(), /*expected*/ None)?;
    assert_eq!(
        request
            .inputs_of_type("agent_message")
            .into_iter()
            .filter(|item| item["author"] == sender)
            .map(|item| item["content"].clone())
            .collect::<Vec<_>>(),
        [json!([{"type":"input_text", "text":result}])]
    );
    Ok(())
}

#[tokio::test]
async fn suspended_tree_records_the_original_unfinished_turns() -> anyhow::Result<()> {
    use codex_core::SuspendedAgentTree;

    let source_server = start_mock_server().await;
    let (source, root_turn, child, child_turn) = start_active_tree(
        &source_server,
        /*finishing*/ None,
        ThreadHistoryMode::Paginated,
    )
    .await?;
    // A single poll establishes the writer fence. Dropping the caller on the
    // current-thread runtime leaves all the actual teardown work to the sessions.
    {
        let pending = source.thread_manager.suspend_agent_tree(&source.codex);
        tokio::pin!(pending);
        assert!(futures::poll!(pending.as_mut()).is_pending());
    }
    let expected = SuspendedAgentTree {
        root_turn_id: Some(root_turn.clone()),
        wake_root_after: None,
        child_turns: HashMap::from([(child.startup_metadata().thread_id, child_turn)]),
    };
    for _ in 0..2 {
        assert_eq!(
            tokio::time::timeout(
                Duration::from_secs(10),
                source.thread_manager.suspend_agent_tree(&source.codex)
            )
            .await??,
            Some(expected.clone())
        );
    }
    Ok(())
}

/// After an interrupt we expect the next request to the model to include both
/// the original tool call and an `"aborted"` `function_call_output`. This test
/// exercises the follow-up flow: it sends another user turn, inspects the mock
/// responses server, and ensures the model receives the synthesized abort.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_tool_records_history_entries() {
    let command = "sleep 60";
    let call_id = "call-history";

    let args = json!({
        "cmd": command,
        "yield_time_ms": 60_000
    })
    .to_string();
    let first_body = sse(vec![
        ev_response_created("resp-history"),
        ev_function_call(call_id, "exec_command", &args),
        ev_completed("resp-history"),
    ]);
    let follow_up_body = sse(vec![
        ev_response_created("resp-followup"),
        ev_completed("resp-followup"),
    ]);

    let server = start_mock_server().await;
    let response_mock = mount_sse_sequence(&server, vec![first_body, follow_up_body]).await;

    let fixture = test_codex()
        .with_model("gpt-5.4")
        .build(&server)
        .await
        .unwrap();
    let codex = Arc::clone(&fixture.codex);

    codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "start history recording".into(),
            text_elements: Vec::new(),
        }]))
        .await
        .unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::ExecCommandBegin(_))).await;

    tokio::time::sleep(Duration::from_secs_f32(0.1)).await;
    codex.submit(Op::Interrupt).await.unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::TurnAborted(_))).await;

    codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "follow up".into(),
            text_elements: Vec::new(),
        }]))
        .await
        .unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::TurnComplete(_))).await;

    let requests = response_mock.requests();
    assert!(
        requests.len() == 2,
        "expected two calls to the responses API, got {}",
        requests.len()
    );

    assert!(
        response_mock.saw_function_call(call_id),
        "function call not recorded in responses payload"
    );
    let output = response_mock
        .function_call_output_text(call_id)
        .expect("missing function_call_output text");
    let re = Regex::new(r"^Wall time: ([0-9]+(?:\.[0-9])?) seconds\naborted by user$")
        .expect("compile regex");
    let captures = re.captures(&output);
    assert_matches!(
        captures.as_ref(),
        Some(caps) if caps.get(1).is_some(),
        "aborted message with elapsed seconds"
    );
    let secs: f32 = captures
        .expect("aborted message with elapsed seconds")
        .get(1)
        .unwrap()
        .as_str()
        .parse()
        .unwrap();
    assert!(
        secs >= 0.1,
        "expected at least one tenth of a second of elapsed time, got {secs}"
    );
    codex.submit(Op::CleanBackgroundTerminals).await.unwrap();
}

/// After an interrupt we persist a model-visible `<turn_aborted>` marker in the conversation
/// history. This test asserts that the marker is included in the next `/responses` request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_persists_turn_aborted_marker_in_next_request() {
    let command = "sleep 60";
    let call_id = "call-turn-aborted-marker";

    let args = json!({
        "cmd": command,
        "yield_time_ms": 60_000
    })
    .to_string();
    let first_body = sse(vec![
        ev_response_created("resp-marker"),
        ev_function_call(call_id, "exec_command", &args),
        ev_completed("resp-marker"),
    ]);
    let follow_up_body = sse(vec![
        ev_response_created("resp-followup"),
        ev_completed("resp-followup"),
    ]);

    let server = start_mock_server().await;
    let response_mock = mount_sse_sequence(&server, vec![first_body, follow_up_body]).await;

    let fixture = test_codex()
        .with_model("gpt-5.4")
        .build(&server)
        .await
        .unwrap();
    let codex = Arc::clone(&fixture.codex);

    codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "start interrupt marker".into(),
            text_elements: Vec::new(),
        }]))
        .await
        .unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::ExecCommandBegin(_))).await;

    tokio::time::sleep(Duration::from_secs_f32(0.1)).await;
    codex.submit(Op::Interrupt).await.unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::TurnAborted(_))).await;

    codex
        .start_or_steer_turn(TurnInputRequest::user_input(vec![UserInput::Text {
            text: "follow up".into(),
            text_elements: Vec::new(),
        }]))
        .await
        .unwrap();

    wait_for_event(&codex, |ev| matches!(ev, EventMsg::TurnComplete(_))).await;

    let requests = response_mock.requests();
    assert_eq!(requests.len(), 2, "expected two calls to the responses API");

    let follow_up_request = &requests[1];
    let user_texts = follow_up_request.message_input_texts("user");
    assert!(
        user_texts
            .iter()
            .any(|text| text.contains("<turn_aborted>")),
        "expected <turn_aborted> marker in follow-up request"
    );
    codex.submit(Op::CleanBackgroundTerminals).await.unwrap();
}
