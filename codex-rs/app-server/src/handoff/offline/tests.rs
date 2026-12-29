use super::*;
use codex_protocol::protocol::EnvironmentConfigState;
use codex_protocol::protocol::TurnEnvironmentRequest;
use codex_protocol::protocol::TurnEnvironmentSelection;
use codex_utils_absolute_path::AbsolutePathBuf;
use pretty_assertions::assert_eq;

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
        terminal_owner: Some(TerminalOwner([1; 32])),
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
    assert!(verified.terminal_owner == saved().terminal_owner);
    let mut legacy = serde_json::to_value(saved())?;
    legacy.as_object_mut().unwrap().remove("terminal_owner");
    let legacy: Saved = serde_json::from_value(legacy)?;
    assert!(
        legacy
            .for_writer(&source, id, None)
            .unwrap()
            .terminal_owner
            .is_none()
    );
    assert!(saved().for_writer(&source, id, None).is_some());
    source.writer = "unrelated".into();
    assert!(saved().for_writer(&source, id, Some("active")).is_none());
    Ok(())
}

#[test]
fn ag_pull_recovery_registers_saved_chats_and_skips_subagents_and_ephemeral() {
    use codex_protocol::protocol::SessionSource;
    use codex_protocol::protocol::SubAgentSource;

    assert!(TurnRecovery::should_register(false, &SessionSource::Cli));
    assert!(TurnRecovery::should_register(false, &SessionSource::VSCode));
    assert!(!TurnRecovery::should_register(true, &SessionSource::Cli));
    assert!(!TurnRecovery::should_register(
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
