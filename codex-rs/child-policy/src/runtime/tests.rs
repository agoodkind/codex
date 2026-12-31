use super::*;
use codex_protocol::AgentPath;
use codex_protocol::ThreadId;
use codex_protocol::protocol::MultiAgentVersion::*;

fn child(agent_path: Option<AgentPath>) -> SessionSource {
    SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
        parent_thread_id: ThreadId::from_u128(1),
        depth: 1,
        agent_path,
        agent_nickname: None,
        agent_role: None,
    })
}

#[test]
fn ag_ordinary_sessions_use_v2_even_when_the_model_prefers_another_version() {
    for model in [None, Some(V1), Some(V2), Some(V3)] {
        assert_eq!(select(true, false, None, None, model), V2);
    }
    assert_eq!(
        select(true, false, Some(&SessionSource::Cli), Some(V3), None),
        V2
    );
}

#[test]
fn ag_legacy_runtime_requires_a_spawned_child_without_an_agent_path() {
    let legacy = child(None);
    let named = child(Some(AgentPath::root().join("worker").unwrap()));
    for resumed in [false, true] {
        assert_eq!(select(true, resumed, Some(&legacy), Some(V1), None), V1);
        assert_eq!(select(true, resumed, Some(&named), Some(V1), None), V2);
        assert_eq!(select(true, resumed, None, Some(V1), None), V2);
    }
}

#[test]
fn ag_v3_requires_a_spawned_child_or_resumed_history() {
    let worker = child(Some(AgentPath::root().join("worker").unwrap()));
    let review = SessionSource::SubAgent(SubAgentSource::Review);
    assert_eq!(select(true, false, Some(&worker), Some(V3), Some(V1)), V3);
    assert_eq!(select(true, false, Some(&review), Some(V3), None), V2);
    assert_eq!(select(true, true, None, Some(V3), Some(V1)), V3);
}

#[test]
fn ag_disabled_configuration_model_or_parent_prevents_worker_selection() {
    let worker = child(None);
    assert_eq!(select(false, true, Some(&worker), Some(V3), None), Disabled);
    assert_eq!(
        select(true, true, Some(&worker), Some(V1), Some(Disabled)),
        Disabled
    );
    assert_eq!(
        select(true, true, Some(&worker), Some(Disabled), Some(V2)),
        Disabled
    );
    assert_eq!(for_turn(true, Some(Disabled), V3), Disabled);
    assert_eq!(for_turn(true, Some(V1), V3), V3);
}
