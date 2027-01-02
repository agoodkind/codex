use super::*;
use codex_history::ResumedHistory;
use codex_protocol::protocol::ThreadSource;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_side_chat_manages_only_workers_in_its_main_chat() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let (_, turn, _) = make_session_and_context_with_auth_config_home_and_rx(
        CodexAuth::from_api_key("dummy"),
        Vec::new(),
        home.path(),
        |_| {},
    )
    .await;
    let mut config = (*turn.config).clone();
    config.features.enable(Feature::MultiAgentV2)?;
    config.features.enable(Feature::Sqlite)?;
    let state = init_state_db(&config).await.expect("initialize test state");
    let manager = ThreadManager::with_models_provider_home_and_state_for_tests(
        CodexAuth::from_api_key("dummy"),
        config.model_provider.clone(),
        config.codex_home.to_path_buf(),
        Arc::new(codex_exec_server::EnvironmentManager::default_for_tests()),
        Some(state),
    );
    let root = manager
        .start_thread(StartThreadOptions::new(config.clone()))
        .await?;
    let mut options = StartThreadOptions::new(config.clone());
    options.thread_source = Some(ThreadSource::Feature(ThreadSource::TUI_SIDE_CHAT.into()));
    let side = manager
        .fork_thread_from_history(
            crate::thread_manager::ForkSnapshot::Interrupted,
            options,
            InitialHistory::Resumed(ResumedHistory {
                conversation_id: root.thread_id,
                history: Arc::new(Vec::new()),
                history_revision: None,
                rollout_path: None,
            }),
        )
        .await?;
    let session = &side.thread.session;
    let step = session.new_default_turn().await;
    let call = |name: &str, args| {
        invocation(
            Arc::clone(session),
            Arc::clone(&step),
            name,
            function_payload(args),
        )
    };
    SpawnAgentHandlerV2::default()
        .handle(call(
            "spawn_agent",
            json!({"task_name":"main:audit","message":"Review","fork_turns":"none"}),
        ))
        .await?;
    let output = ListAgentsHandlerV2
        .handle(call("list_agents", json!({"path_prefix":"main:"})))
        .await?;
    let (text, _) = expect_text_output(output);
    let roster: serde_json::Value = serde_json::from_str(&text)?;
    assert_eq!(roster["mainThreadId"], json!(root.thread_id));
    let worker = &roster["agents"][0];
    assert_eq!(worker["path"], "/root/audit");
    assert!(
        side.thread
            .resolve_agent_reference("/root/audit")
            .await
            .is_err()
    );
    let id = root.thread.resolve_agent_reference("/root/audit").await?;
    assert_eq!(worker["target"], format!("main:{id}"));
    let followup = FollowupTaskHandlerV2
        .handle(call(
            "followup_task",
            json!({"target":worker["target"],"message":"Continue"}),
        ))
        .await?;
    let (text, _) = expect_text_output(followup);
    assert!(text.contains(&id.to_string()));
    for invalid in [root.thread_id, side.thread_id, ThreadId::new()] {
        assert!(
            InterruptAgentHandler
                .handle(call(
                    "interrupt_agent",
                    json!({"target":format!("main:{invalid}")})
                ))
                .await
                .is_err()
        );
    }
    Ok(())
}
