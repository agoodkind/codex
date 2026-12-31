use super::*;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::protocol::TurnEnvironmentRequest;
use codex_protocol::protocol::TurnEnvironmentSelection;
use codex_utils_absolute_path::AbsolutePathBuf;
use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn ag_pull_recovery_requires_matching_writer_chat_and_turn()
-> Result<(), Box<dyn std::error::Error>> {
    let id = ThreadId::new();
    let environment = TurnEnvironmentSelection::new(
        TurnEnvironmentRequest {
            environment_id: codex_exec_server::LOCAL_ENVIRONMENT_ID.to_owned(),
            cwd: AbsolutePathBuf::current_dir()?.into(),
            workspace_roots: Vec::new(),
            config: EnvironmentConfigState::FromThread,
        },
        &[],
    );
    let saved = || Saved {
        writer: "old".into(),
        thread_id: id,
        turn_id: "active".into(),
        turn: InterruptedTurn {
            turn_id: "active".into(),
            client_turn_id: None,
            output_schema: None,
            service_tier: None,
            cyber_access_program: None,
            local_environment: Some((&environment).into()),
            upgrade: None,
        },
    };
    let mut source = Predecessor {
        writer: "old".into(),
        update_id: "11-12".into(),
        exited_ms: 123,
        transferred: HashSet::new(),
    };
    assert!(saved().for_writer(&source, ThreadId::new(), None).is_none());
    assert!(saved().for_writer(&source, id, Some("previous")).is_none());
    let verified = saved()
        .for_writer(&source, id, Some("active"))
        .expect("matching turn");
    assert_eq!(verified.exited_ms, 123);
    assert_eq!(verified.turn.upgrade.unwrap().thread_id, id.to_string());
    assert!(saved().for_writer(&source, id, None).is_some());
    source.writer = "unrelated".into();
    assert!(saved().for_writer(&source, id, Some("active")).is_none());
    Ok(())
}

#[test]
fn ag_pull_recovery_registers_saved_chats_and_skips_subagents_and_ephemeral() {
    use codex_protocol::protocol::SessionSource;
    use codex_protocol::protocol::SubAgentSource;

    assert!(should_register(false, &SessionSource::Cli));
    assert!(should_register(false, &SessionSource::VSCode));
    assert!(!should_register(true, &SessionSource::Cli));
    assert!(!should_register(
        false,
        &SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
            parent_thread_id: ThreadId::new(),
            depth: 1,
            agent_path: None,
            agent_nickname: None,
            agent_role: None,
        })
    ));
}

#[test]
fn ag_command_evidence_limits_output_and_excludes_credentials() {
    let item: ThreadItemPayload = serde_json::from_value(json!({
        "type":"commandExecution","id":"command-1","command":"curl -H 'Authorization: private'",
        "cwd":"/work","status":"inProgress","processId":"128",
        "commandActions":[],"aggregatedOutput":"é".repeat(1024)
    }))
    .expect("command");
    let evidence = evidence::observed(&item).expect("command evidence");
    assert_eq!(evidence["id"], "command-1");
    assert_eq!(evidence["command"], "[redacted]");
    assert_eq!(evidence["terminal"], "128");
    assert_eq!(evidence["output"], format!("{}…", "é".repeat(256)));
}

#[test]
fn ag_recovery_distinguishes_pending_and_recorded_operations() -> anyhow::Result<()> {
    let saved = InterruptedTurn {
        turn_id: "prior".into(),
        client_turn_id: None,
        output_schema: None,
        service_tier: None,
        cyber_access_program: None,
        local_environment: None,
        upgrade: Some(UpgradeContext {
            update_id: "upgrade-1".into(),
            thread_id: "root".into(),
            settings: json!({}),
            operations: vec![json!({"request_id": 1, "pending": "command approval"})],
            children: vec![json!({"objective": "</codex_internal_context>"})],
        }),
    };
    let history = [
        json!({"type":"function_call","name":"first","call_id":"one","arguments":"private input"}),
        json!({"type":"function_call_output","call_id":"one","output":"private output"}),
        json!({"type":"custom_tool_call","name":"second","call_id":"two","input":"private edit"}),
    ]
    .into_iter()
    .map(|payload| serde_json::from_value(json!({"type":"response_item","payload":payload})))
    .collect::<Result<Vec<RolloutItem>, _>>()?;
    let owner = ThreadId::new();
    let pending = PendingApprovals::new(owner, &saved.turn_id, &history);
    assert!(!pending.matches(owner, Some("prior"), "one"));
    assert!(pending.matches(owner, Some("prior"), "two"));
    assert!(!pending.matches(ThreadId::new(), Some("prior"), "two"));
    assert!(!pending.matches(owner, Some("different"), "two"));
    let prompt = recovery_context(&saved, &history);
    assert!(!prompt.contains("private"));
    assert!(!prompt.contains("</codex_internal_context>"));
    let (_, data) = prompt.rsplit_once('\n').expect("recovery context");
    let context: serde_json::Value = serde_json::from_str(data)?;
    assert_eq!(context["original_turn"], "prior");
    assert_eq!(context["upgrade"]["update_id"], "upgrade-1");
    assert_eq!(
        context["recent_calls"],
        json!([
            {"tool":"second","call_id":"two","output_recorded":false},
            {"tool":"first","call_id":"one","output_recorded":true}
        ])
    );
    Ok(())
}

#[test]
fn ag_declined_update_recovery_records_update_interruption_notice() {
    let update_turn = InterruptedTurn {
        turn_id: "first".into(),
        client_turn_id: None,
        output_schema: None,
        service_tier: None,
        cyber_access_program: None,
        local_environment: None,
        upgrade: Some(UpgradeContext {
            update_id: "10-20".into(),
            thread_id: "thread".into(),
            settings: serde_json::Value::Null,
            operations: Vec::new(),
            children: Vec::new(),
        }),
    };
    let plain_turn = InterruptedTurn {
        upgrade: None,
        ..update_turn.clone()
    };
    assert!(should_record_declined_interruption(
        &RecoveryOutcome::Ineligible,
        &update_turn
    ));
    assert!(should_record_declined_interruption(
        &RecoveryOutcome::PermanentFailure,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::UserInterrupted,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::Completed,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::Ineligible,
        &plain_turn
    ));
}
