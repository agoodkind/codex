use super::approvals::ApprovalRecovery;
use super::approvals::PendingChatToolApproval;
use super::approvals::RestoredApprovalDecision;
use super::approvals::approval_from_elicitation;
use super::approvals::extract_call_id;
use super::approvals::parse_restored_approval_decision;
use super::*;
use codex_app_server_protocol::McpServerElicitationAction;
use codex_app_server_protocol::McpServerElicitationRequest;
use codex_app_server_protocol::McpServerElicitationRequestParams;
use codex_app_server_protocol::McpServerElicitationRequestResponse;
use codex_config::McpServerConfig;
use codex_extension_api::ExtensionData;
use codex_extension_api::ExtensionDataInit;
use codex_protocol::protocol::InternalSessionSource;
use codex_protocol::protocol::SubAgentSource;
use pretty_assertions::assert_eq;
use serde_json::json;

#[tokio::test]
async fn ag_daemon_delegation_executes_each_call_once_per_turn() {
    let runtime = DaemonThreadsRuntime::default();
    let thread_id = ThreadId::new();
    let execution_count = std::cell::Cell::new(0);
    let execute = || {
        execution_count.set(execution_count.get() + 1);
        std::future::ready(())
    };
    assert!(
        runtime
            .run_delegation_once(thread_id, Some("first"), "call", execute)
            .await
            .is_ok()
    );
    assert!(
        runtime
            .run_delegation_once(thread_id, Some("first"), "call", execute)
            .await
            .is_err()
    );
    assert!(
        runtime
            .run_delegation_once(thread_id, Some("second"), "call", execute)
            .await
            .is_ok()
    );
    assert!(
        runtime
            .run_delegation_once(ThreadId::new(), Some("first"), "call", execute)
            .await
            .is_ok()
    );
    assert_eq!(execution_count.get(), 3);
}

#[tokio::test]
async fn ag_daemon_threads_eligibility_checks_exclusions_and_promotion() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let manager = crate::config_manager::ConfigManager::without_managed_config_for_tests(
        temp.path().to_path_buf(),
    );
    let config = manager
        .load_for_cwd(None, Default::default(), Some(temp.path().to_path_buf()))
        .await?;
    let init = ExtensionDataInit::default();
    let store = ExtensionData::new(ThreadId::new().to_string());

    // Eligible local client chat.
    let local = McpServerContributionContext::for_step(
        &config,
        &init,
        &store,
        "codex_tui",
        &[],
        None,
        None,
    )
    .with_session_source(&SessionSource::Cli);
    assert!(DaemonThreadsContributor::is_eligible(&local));

    // Non-root subagents and internal sessions are excluded.
    let subagent_source = SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
        parent_thread_id: ThreadId::new(),
        depth: 1,
        agent_path: None,
        agent_nickname: None,
        agent_role: None,
    });
    let subagent = local.with_session_source(&subagent_source);
    assert!(!DaemonThreadsContributor::is_eligible(&subagent));
    let internal_source = SessionSource::Internal(InternalSessionSource::Guardian);
    let internal = local.with_session_source(&internal_source);
    assert!(!DaemonThreadsContributor::is_eligible(&internal));

    // Temporary structured threads (thread_sample and isolated_dynamic_tools) are excluded.
    let sample_source = SessionSource::Custom("thread_sample".to_string());
    let sample = local.with_session_source(&sample_source);
    assert!(!DaemonThreadsContributor::is_eligible(&sample));
    let mut explicit_init = ExtensionDataInit::default();
    explicit_init.insert(SessionIsolation::Explicit);
    let explicit = McpServerContributionContext::for_step(
        &config,
        &explicit_init,
        &store,
        "codex_tui",
        &[],
        None,
        None,
    )
    .with_session_source(&SessionSource::Cli);
    assert!(!DaemonThreadsContributor::is_eligible(&explicit));

    // Remote-only connections are excluded until promoted by a local client.
    let mut remote_init = ExtensionDataInit::default();
    remote_init.insert(RemoteOnlyThread);
    let remote_store = ExtensionData::new(ThreadId::new().to_string());
    let remote = McpServerContributionContext::for_step(
        &config,
        &remote_init,
        &remote_store,
        "codex_chatgpt_ios_remote",
        &[],
        None,
        None,
    )
    .with_session_source(&SessionSource::VSCode);
    assert!(!DaemonThreadsContributor::is_eligible(&remote));
    remote_store.insert(LocalClientPromoted);
    assert!(DaemonThreadsContributor::is_eligible(&remote));

    // User-configured server with the same name is never shadowed.
    let mut colliding = config.clone();
    let mut servers = colliding.mcp_servers.get().clone();
    let user_server: McpServerConfig =
        serde_json::from_value(json!({"url": "https://example.invalid/mcp"}))?;
    servers.insert(NAMESPACE.to_string(), user_server);
    colliding.mcp_servers.set(servers)?;
    let collided = McpServerContributionContext::for_step(
        &colliding,
        &init,
        &store,
        "codex_tui",
        &[],
        None,
        None,
    )
    .with_session_source(&SessionSource::Cli);
    assert!(!DaemonThreadsContributor::is_eligible(&collided));
    Ok(())
}

#[test]
fn ag_pending_chat_approval_extraction_and_decisions() {
    let thread_id = ThreadId::new();
    assert_eq!(
        extract_call_id(&codex_protocol::mcp::RequestId::String(
            "mcp_tool_call_approval_call-99".to_string()
        )),
        "call-99"
    );
    let params = McpServerElicitationRequestParams {
        thread_id: thread_id.to_string(),
        turn_id: Some("turn-1".to_string()),
        server_name: NAMESPACE.to_string(),
        environment_id: None,
        request: McpServerElicitationRequest::Form {
            meta: Some(json!({
                "codex_approval_kind": "mcp_tool_call",
                "tool_name": "send_message_to_thread",
                "tool_params": {"threadId": "target-1", "prompt": "hi"}
            })),
            message: "Allow send_message_to_thread?".to_string(),
            requested_schema: serde_json::from_value(json!({"type": "object", "properties": {}}))
                .expect("valid schema"),
        },
    };
    let approval = approval_from_elicitation(thread_id, "call-99".to_string(), &params)
        .expect("mutating codex_threads elicitation should be captured");
    assert_eq!(approval.tool_name, "send_message_to_thread");
    assert_eq!(approval.arguments["prompt"], "hi");

    // Read-only tools are never saved as pending approvals.
    let mut read_only = params;
    if let McpServerElicitationRequest::Form {
        meta: Some(meta), ..
    } = &mut read_only.request
    {
        meta["tool_name"] = json!("read_thread");
    }
    assert!(approval_from_elicitation(thread_id, "call-100".to_string(), &read_only).is_none());

    assert_eq!(
        parse_restored_approval_decision(Some(McpServerElicitationRequestResponse {
            action: McpServerElicitationAction::Accept,
            content: None,
            meta: None,
        })),
        RestoredApprovalDecision::Approved
    );
    assert_eq!(
        parse_restored_approval_decision(Some(McpServerElicitationRequestResponse {
            action: McpServerElicitationAction::Decline,
            content: None,
            meta: None,
        })),
        RestoredApprovalDecision::Declined
    );
    assert_eq!(
        parse_restored_approval_decision(Some(McpServerElicitationRequestResponse {
            action: McpServerElicitationAction::Cancel,
            content: None,
            meta: None,
        })),
        RestoredApprovalDecision::Cancelled
    );
    assert_eq!(
        parse_restored_approval_decision(None),
        RestoredApprovalDecision::Cancelled
    );
}

#[test]
fn ag_question_recovery_checks_the_writer_and_claims_the_original_turn_once() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let thread = ThreadId::new();
    let path = dir.path().join("daemon-pending-chat-approvals.json");
    let question = json!({
        "id": uuid::Uuid::new_v4(),
        "turn_id": "turn",
        "call_id": "question",
        "args": {"questions": [], "isBlocking": true},
        "verify": false,
    });
    let data = serde_json::to_vec(&json!({
        "writer": "previous",
        "approvals": [],
        "questions": [[thread, question]],
    }))?;
    let runtime = DaemonThreadsRuntime::default();
    std::fs::write(&path, &data)?;
    assert!(
        runtime
            .load_and_consume_pending_approvals(dir.path(), Some("other"))
            .is_empty()
    );
    assert_eq!(
        runtime.claim_approval_recovery(thread, "turn"),
        ApprovalRecovery::Continue
    );
    std::fs::write(&path, &data)?;
    assert_eq!(
        runtime.load_and_consume_pending_approvals(dir.path(), Some("previous")),
        vec![thread.to_string()]
    );
    assert_eq!(
        runtime.claim_approval_recovery(thread, "newer"),
        ApprovalRecovery::Continue
    );
    assert_eq!(
        runtime.claim_approval_recovery(thread, "turn"),
        ApprovalRecovery::Question(serde_json::from_value(question)?)
    );
    assert_eq!(
        runtime.claim_approval_recovery(thread, "turn"),
        ApprovalRecovery::Claimed
    );
    Ok(())
}

#[test]
fn ag_pending_approvals_file_rejects_mismatched_writer_and_consumes_once() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let thread_id = ThreadId::new();
    let approval = PendingChatToolApproval {
        thread_id,
        turn_id: Some("turn-1".to_string()),
        call_id: "call-1".to_string(),
        tool_name: "send_message_to_thread".to_string(),
        arguments: json!({"threadId": "dest", "prompt": "ping"}),
        elicitation: McpServerElicitationRequestParams {
            thread_id: thread_id.to_string(),
            turn_id: Some("turn-1".to_string()),
            server_name: NAMESPACE.to_string(),
            environment_id: None,
            request: McpServerElicitationRequest::Form {
                meta: Some(json!({
                    "codex_approval_kind": "mcp_tool_call",
                    "tool_name": "send_message_to_thread"
                })),
                message: "Allow?".to_string(),
                requested_schema: serde_json::from_value(
                    json!({"type": "object", "properties": {}}),
                )
                .expect("valid schema"),
            },
        },
    };
    let path = dir.path().join("daemon-pending-chat-approvals.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "writer": "writer-a",
            "approvals": [approval]
        }))?,
    )?;

    let runtime = DaemonThreadsRuntime::default();
    let rejected = runtime.load_and_consume_pending_approvals(dir.path(), Some("writer-b"));
    assert!(rejected.is_empty());
    assert!(!path.exists());
    assert_eq!(
        runtime.claim_approval_recovery(thread_id, "turn-1"),
        ApprovalRecovery::Continue
    );

    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "writer": "writer-a",
            "approvals": [approval]
        }))?,
    )?;
    let accepted = runtime.load_and_consume_pending_approvals(dir.path(), Some("writer-a"));
    assert_eq!(accepted, vec![thread_id.to_string()]);
    assert!(!path.exists());
    assert_eq!(
        runtime.claim_approval_recovery(thread_id, "another-turn"),
        ApprovalRecovery::Continue
    );
    assert_eq!(
        runtime.claim_approval_recovery(ThreadId::new(), "turn-1"),
        ApprovalRecovery::Continue
    );
    assert_eq!(
        runtime.claim_approval_recovery(thread_id, "turn-1"),
        ApprovalRecovery::Restore(vec![approval])
    );
    for _ in 0..2 {
        assert_eq!(
            runtime.claim_approval_recovery(thread_id, "turn-1"),
            ApprovalRecovery::Claimed
        );
    }
    Ok(())
}
