//! [ag] Verify the fork's tool selection and worker registry across cold resumes.
use super::*;
use codex_core::ThreadManager;
use codex_protocol::protocol::MultiAgentVersion;
use core_test_support::responses::mount_sse_once;
use pretty_assertions::assert_eq;
use test_case::test_case;

fn builder(version: Option<MultiAgentVersion>) -> core_test_support::test_codex::TestCodexBuilder {
    test_codex()
        .with_model_info_override("gpt-5.5", move |model| {
            model.multi_agent_version = version;
            model.tool_mode = Some(codex_protocol::openai_models::ToolMode::Direct);
        })
        .with_config(|config| {
            config.features.disable(Feature::MultiAgentV2).unwrap();
            config
                .features
                .disable(Feature::WakeOnAgentMessages)
                .unwrap();
        })
}

#[test_case(Some(MultiAgentVersion::V1), true, true; "v1")]
#[test_case(Some(MultiAgentVersion::V2), true, true; "v2")]
#[test_case(Some(MultiAgentVersion::V3), true, true; "v3")]
#[test_case(None, true, true; "unspecified")]
#[test_case(Some(MultiAgentVersion::Disabled), true, false; "disabled model")]
#[test_case(Some(MultiAgentVersion::V2), false, false; "disabled configuration")]
#[tokio::test]
async fn ag_new_chat_tools(
    version: Option<MultiAgentVersion>,
    allow_agents: bool,
    enabled: bool,
) -> Result<()> {
    let server = start_mock_server().await;
    let test = builder(version)
        .with_config(move |config| config.agents_enabled = allow_agents)
        .with_thread_manager(ThreadManager::with_unified_subagents)
        .build_with_auto_env(&server)
        .await?;
    let mock = mount_sse_once(&server, sse(vec![ev_completed("ready")])).await;
    test.submit_turn("Check the available tools.").await?;
    let tools = mock.single_request().body_json()["tools"].to_string();
    assert_eq!(tools.contains("interrupt_agent"), enabled);
    assert_eq!(tools.contains("followup_task"), enabled);
    assert!(!tools.contains("multi_agent_v1"));
    assert!(!tools.contains("stop_agent"));
    test.codex.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn ag_resume_preserves_v3_tools() -> Result<()> {
    let server = start_mock_server().await;
    let old = builder(Some(MultiAgentVersion::V3))
        .build_with_auto_env(&server)
        .await?;
    mount_sse_once(&server, sse(vec![ev_completed("first")])).await;
    old.submit_turn("Start a V3 conversation.").await?;
    let resumed = builder(Some(MultiAgentVersion::V1))
        .with_thread_manager(ThreadManager::with_unified_subagents)
        .restart(&server, &old)
        .await?;
    let mock = mount_sse_once(&server, sse(vec![ev_completed("second")])).await;
    resumed.submit_turn("Continue.").await?;
    let tools = mock.single_request().body_json()["tools"].to_string();
    assert!(tools.contains("stop_agent"));
    assert!(!tools.contains("interrupt_agent"));
    resumed.codex.shutdown_and_wait().await?;
    Ok(())
}

#[tokio::test]
async fn ag_legacy_chat_restores_named_worker_on_second_resume() -> Result<()> {
    let server = start_mock_server().await;
    let legacy = || builder(Some(MultiAgentVersion::V1));
    let unified = || legacy().with_thread_manager(ThreadManager::with_unified_subagents);
    let old = legacy().build_with_auto_env(&server).await?;
    mount_sse_once(
        &server,
        sse(vec![
            ev_assistant_message("old", "Historical result"),
            ev_completed("legacy"),
        ]),
    )
    .await;
    old.submit_turn("Save the result.").await?;
    let first = unified().restart(&server, &old).await?;
    let mut children = first.thread_manager.subscribe_thread_created();
    let spawn = mount_root_collaboration_call(
        &server,
        FIRST_PROMPT,
        "create-worker",
        "spawn_agent",
        json!({"task_name":"review", "message": FIRST_TASK, "fork_turns":"none"}),
    )
    .await;
    mount_completed_worker(&server, FIRST_TASK, "create-worker").await;
    first.submit_turn(FIRST_PROMPT).await?;
    let output = spawn
        .function_call_output_text("create-worker")
        .context("spawn output")?;
    assert!(output.contains("/root/review"), "{output}");
    let worker_id = children.recv().await?;
    let worker = first.thread_manager.get_thread(worker_id).await?;
    core_test_support::wait_for_successful_turn(&worker).await;
    worker.shutdown_and_wait().await?;
    drop(worker);
    let second = unified().restart(&server, &first).await?;
    let followup = mount_root_collaboration_call(
        &server,
        "Continue the review",
        "continue-worker",
        "followup_task",
        json!({"target":"review","message":SECOND_TASK}),
    )
    .await;
    let restored = mount_completed_worker(&server, SECOND_TASK, "continue-worker").await;
    second.submit_turn("Continue the review").await?;
    assert_eq!(
        followup
            .function_call_output_text("continue-worker")
            .as_deref(),
        Some("")
    );
    assert!(
        followup
            .single_request()
            .body_contains_text("Historical result")
    );
    let resumed_worker = second.thread_manager.get_thread(worker_id).await?;
    core_test_support::wait_for_successful_turn(&resumed_worker).await;
    assert!(restored.single_request().body_contains_text(FIRST_TASK));
    second.codex.shutdown_and_wait().await?;
    Ok(())
}
