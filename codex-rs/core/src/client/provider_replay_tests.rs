//! [ag] Verify the input sent after a cold resume against the active client's input.

use super::*;
use crate::responses_metadata::CodexResponsesRequestKind;
use crate::responses_metadata::CompactionTurnMetadata;
use crate::session::session::Session;
use crate::session::tests::attach_in_memory_thread_store;
use crate::session::tests::make_session_and_context;
use codex_analytics::CompactionImplementation;
use codex_analytics::CompactionPhase;
use codex_analytics::CompactionReason;
use codex_analytics::CompactionTrigger;
use codex_context_fragments::AnnotatedContent;
use codex_context_fragments::message_from_parts;
use codex_history::InitialHistory;
use codex_history::ResponseItemEnvelope;
use codex_history::ResumedHistory;
use codex_history::RolloutItem;
use codex_protocol::error::Result;
use codex_protocol::models::ContentItemKind;
use codex_protocol::models::ContentItemMetadata;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::HistoryPosition;
use codex_protocol::protocol::SessionMeta;
use codex_protocol::protocol::SessionMetaLine;
use codex_protocol::protocol::ThreadHistoryMode;
use codex_protocol::protocol::ThreadSettingsAppliedEvent;
use codex_thread_store::ThreadStore;
use pretty_assertions::assert_eq;

fn request(client: &ModelClient, input: &[ResponseItemEnvelope]) -> serde_json::Value {
    build_input(client, input, CodexResponsesRequestKind::Turn).expect("build Responses request")
}

fn build_input(
    client: &ModelClient,
    input: &[ResponseItemEnvelope],
    kind: CodexResponsesRequestKind,
) -> Result<serde_json::Value> {
    let mut metadata = test_responses_metadata_for_client(
        client,
        None,
        format!("{}:0", client.state.thread_id),
        None,
        TestCodexResponsesRequestKind::Turn,
    );
    metadata.request_kind = Some(kind);
    let request = client.build_responses_request(
        &Prompt {
            input: input.iter().map(|entry| entry.item.clone()).collect(),
            base_instructions: BaseInstructions {
                text: "current instructions".to_owned(),
                provenance: None,
            },
            ..Default::default()
        },
        &test_model_info(),
        None,
        codex_protocol::config_types::ReasoningSummary::None,
        None,
        &metadata,
        false,
    )?;
    Ok(serde_json::to_value(request).unwrap()["input"].take())
}

fn reasoning(id: &str, turn: &str) -> ResponseItemEnvelope {
    let mut item: ResponseItem = serde_json::from_value(json!({
        "type": "reasoning", "id": id, "encrypted_content": id,
        "summary": [{"type":"summary_text","text":turn}]
    }))
    .unwrap();
    item.set_turn_id_if_missing(turn);
    ResponseItemEnvelope::new(item)
}

fn client(id: ThreadId) -> ModelClient {
    test_model_client_with_ids(id, SessionSource::Cli, thread_context_ids())
}

async fn resume(owner: ThreadId, records: &[RolloutItem], store: &dyn ThreadStore) -> ModelClient {
    let stored = codex_rollout::persisted_rollout_items(records, ThreadHistoryMode::Paginated);
    let serialized = serde_json::to_vec(&stored).unwrap();
    let history = InitialHistory::Resumed(ResumedHistory {
        conversation_id: owner,
        history: Arc::new(serde_json::from_slice(&serialized).unwrap()),
        rollout_path: None,
        history_revision: None,
    });
    let outputs = Session::provider_replay_outputs(&history, "gemini", false, store).await;
    client(owner).with_provider_outputs(outputs)
}

#[tokio::test]
async fn ag_provider_replay_restores_legacy_paginated_fork_input() {
    let (mut parent, _) = make_session_and_context().await;
    let store = attach_in_memory_thread_store(&mut parent).await;
    let owner = ThreadId::new();
    let parent_id = parent.thread_id();
    let mut settings = parent.thread_settings_snapshot().await;
    assert_ne!(settings.model_provider_id, "gemini");
    settings.model_provider_id = "gemini".into();
    let select = |id| {
        RolloutItem::EventMsg(EventMsg::ThreadSettingsApplied(
            ThreadSettingsAppliedEvent {
                thread_id: Some(id),
                thread_settings: settings.clone(),
            },
        ))
    };
    let mut question: ResponseItem = serde_json::from_value(json!({
        "type": "function_call", "name": "request_user_input", "id": "fc_question",
        "call_id": "ask", "arguments": "{}"
    }))
    .unwrap();
    question.set_turn_id_if_missing("child");
    let mut items = vec![
        ResponseItemEnvelope::new(ContextualUserFragment::into(BaseInstructionsFragment(
            "stale instructions".to_owned(),
        ))),
        reasoning("rs_inherited", "parent"),
        reasoning("rs_late", "parent"),
        reasoning("rs_local", "child"),
        ResponseItemEnvelope::new(message_from_parts(
            "developer",
            vec![
                AnnotatedContent::text(
                    "stale tools",
                    ContentItemKind("tools.deferred_namespaces".into()),
                    ContentItemMetadata::harness(),
                ),
                AnnotatedContent::text(
                    "updated workspace rules",
                    ContentItemKind("permissions".into()),
                    ContentItemMetadata::harness(),
                ),
            ],
        )),
        ResponseItemEnvelope::new(question),
    ];
    let records = vec![
        RolloutItem::SessionMeta(Box::new(SessionMetaLine {
            meta: SessionMeta {
                id: owner,
                session_id: parent_id.into(),
                model_provider: Some("gemini".into()),
                history_base: Some(HistoryPosition {
                    thread_id: parent_id,
                    end_ordinal_exclusive: 10,
                    end_byte_offset: 100,
                }),
                forked_from_id: Some(parent_id),
                ..Default::default()
            },
            git: None,
        })),
        select(parent_id),
        RolloutItem::ResponseItem(items[0].clone()),
        RolloutItem::ResponseItem(items[1].clone()),
        select(owner),
        RolloutItem::EventMsg(
            serde_json::from_value(json!({
                "type":"task_started","turn_id":"child","model_context_window":null
            }))
            .unwrap(),
        ),
        RolloutItem::ResponseItem(items[2].clone()),
        RolloutItem::ResponseItem(items[3].clone()),
        RolloutItem::ResponseItem(items[4].clone()),
        RolloutItem::ResponseItem(items[5].clone()),
    ];
    let warm = client(owner).with_provider_outputs(Some(
        [
            items[3].item.id().unwrap().clone(),
            items[5].item.id().unwrap().clone(),
        ]
        .into(),
    ));
    let preceding = request(&warm, &items);
    let cold = resume(owner, &records, store.as_ref()).await;
    items.push(ResponseItemEnvelope::new(
        ResponseInputItem::FunctionCallOutput {
            call_id: "ask".into(),
            output: FunctionCallOutputPayload::from_text("approved".into()),
        }
        .into(),
    ));
    let input = request(&cold, &items);
    assert_eq!(input, request(&warm, &items));
    assert_eq!(input.as_array().unwrap().len(), 5);
    assert_eq!(
        &input.as_array().unwrap()[..4],
        preceding.as_array().unwrap().as_slice()
    );
    assert_eq!(input[3]["name"], "request_user_input");
    assert_eq!(input[3]["call_id"], "ask");
    assert_eq!(input[4]["type"], "function_call_output");
    assert_eq!(input[4]["call_id"], input[3]["call_id"]);
    assert_eq!(input[4]["output"], "approved");
    assert_eq!(input[1]["encrypted_content"], "rs_local");
    assert_eq!(
        input[2]["content"],
        json!([{"type":"input_text","text":"updated workspace rules"}])
    );
}

#[tokio::test]
async fn ag_provider_replay_keeps_only_child_outputs_across_compaction_and_switch_back() {
    let (session, _) = make_session_and_context().await;
    let owner = session.thread_id();
    let mut items = vec![
        reasoning("rs_parent", "parent"),
        reasoning("rs_child", "child"),
    ];
    let warm =
        client(owner).with_provider_outputs(Some([items[1].item.id().unwrap().clone()].into()));
    let parent = client(ThreadId::new())
        .with_provider_outputs(Some([items[0].item.id().unwrap().clone()].into()));
    parent.record_provider_replay("gemini", &mut items[..1]);
    warm.record_provider_replay("gemini", &mut items[1..]);
    let store = codex_thread_store::InMemoryThreadStore::default();
    let mut records = items
        .iter()
        .cloned()
        .map(RolloutItem::ResponseItem)
        .collect::<Vec<_>>();
    let cold = resume(owner, &records, &store).await;
    assert_eq!(request(&cold, &items), request(&warm, &items));

    warm.record_provider_replay("gemini", &mut items);
    let mut checkpoint: codex_history::CompactedItem =
        serde_json::from_value(json!({"message":"summary","window_number":2})).unwrap();
    checkpoint.replacement_history = Some(items.clone());
    records = vec![RolloutItem::Compacted(Box::new(checkpoint))];
    let resumed = resume(owner, &records, &store).await;
    assert_eq!(request(&resumed, &items), request(&warm, &items));

    let mut settings = session.thread_settings_snapshot().await;
    for provider in ["other", "gemini"] {
        settings.model_provider_id = provider.into();
        records.push(RolloutItem::EventMsg(EventMsg::ThreadSettingsApplied(
            ThreadSettingsAppliedEvent {
                thread_id: Some(owner),
                thread_settings: settings.clone(),
            },
        )));
    }
    let switched_back = resume(owner, &records, &store).await;
    assert_eq!(request(&switched_back, &items).as_array().unwrap().len(), 1);
}

#[test]
fn ag_provider_switch_rejects_compaction_without_a_final_trigger() {
    let client = client(ThreadId::new()).with_provider_history_boundary(true);
    let kind = CodexResponsesRequestKind::Compaction(CompactionTurnMetadata::new(
        CompactionTrigger::Manual,
        CompactionReason::UserRequested,
        CompactionImplementation::ResponsesCompactionV2,
        CompactionPhase::StandaloneTurn,
    ));
    let error = build_input(&client, &[reasoning("previous", "turn")], kind).unwrap_err();
    assert!(matches!(
        error.details(),
        CodexErrorDetails::InvalidRequest(_)
    ));
}

#[tokio::test]
async fn ag_provider_replay_preserves_only_the_current_compaction_trigger() {
    let owner = ThreadId::new();
    let warm = client(owner).with_provider_history_boundary(true);
    let mut history = vec![reasoning("previous", "turn")];
    warm.record_provider_replay("gemini", &mut history);
    let store = codex_thread_store::InMemoryThreadStore::default();
    let cold = resume(
        owner,
        &[RolloutItem::ResponseItem(history[0].clone())],
        &store,
    )
    .await;
    let trigger = ResponseItemEnvelope::new(ResponseItem::CompactionTrigger {});
    history.insert(0, trigger.clone());
    history.push(trigger);
    for (client, cause, reason, phase) in [
        (
            &warm,
            CompactionTrigger::Auto,
            CompactionReason::ContextLimit,
            CompactionPhase::MidTurn,
        ),
        (
            &cold,
            CompactionTrigger::Auto,
            CompactionReason::ContextLimit,
            CompactionPhase::PreTurn,
        ),
        (
            &cold,
            CompactionTrigger::Manual,
            CompactionReason::UserRequested,
            CompactionPhase::StandaloneTurn,
        ),
    ] {
        let kind = CodexResponsesRequestKind::Compaction(CompactionTurnMetadata::new(
            cause,
            reason,
            CompactionImplementation::ResponsesCompactionV2,
            phase,
        ));
        let compact = build_input(client, &history, kind).unwrap();
        let turn = request(client, &history);
        for input in [&compact, &turn] {
            assert_eq!(input[0]["role"], "developer");
            assert_eq!(input[0]["content"][0]["text"], "current instructions");
        }
        assert_eq!(compact.as_array().unwrap().len(), 2);
        assert_eq!(compact[1], json!({"type": "compaction_trigger"}));
        assert_eq!(turn.as_array().unwrap().len(), 1);
    }
}

#[test]
fn ag_provider_switch_drops_encrypted_agent_messages_and_non_durable_controls() {
    let client = test_model_client(SessionSource::Cli).with_provider_history_boundary(true);
    let encrypted_delivery: ResponseItem = serde_json::from_value(json!({
        "type": "agent_message",
        "id": "amsg_encrypted",
        "author": "/root/restart",
        "recipient": "/root",
        "content": [
            {
                "type": "input_text",
                "text": "Message Type: MESSAGE\nTask name: /root\nSender: /root/restart\nPayload:\n"
            },
            {
                "type": "encrypted_content",
                "encrypted_content": "opaque-ciphertext"
            }
        ],
        "internal_chat_message_metadata_passthrough": {
            "turn_id": "turn_old"
        }
    }))
    .unwrap();
    let plaintext_delivery: ResponseItem = serde_json::from_value(json!({
        "type": "agent_message",
        "id": "amsg_plain",
        "author": "/root/restart",
        "recipient": "/root",
        "content": [
            {
                "type": "input_text",
                "text": "Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/restart\nPayload:\nRestart check finished."
            }
        ],
        "internal_chat_message_metadata_passthrough": {
            "turn_id": "turn_old"
        }
    }))
    .unwrap();
    let blank_delivery: ResponseItem = serde_json::from_value(json!({
        "type": "agent_message",
        "id": "amsg_blank",
        "author": "/root/restart",
        "recipient": "/root",
        "content": [
            {
                "type": "input_text",
                "text": "   "
            }
        ]
    }))
    .unwrap();
    let encrypted_tool_output: ResponseItem = serde_json::from_value(json!({
        "type": "function_call_output",
        "call_id": "call_1",
        "output": [
            {
                "type": "encrypted_content",
                "encrypted_content": "opaque-tool-output"
            }
        ]
    }))
    .unwrap();
    let compaction_trigger: ResponseItem = serde_json::from_value(json!({
        "type": "compaction_trigger"
    }))
    .unwrap();
    let unknown_item: ResponseItem = serde_json::from_value(json!({
        "type": "future_provider_item"
    }))
    .unwrap();

    let prompt = Prompt {
        input: vec![
            encrypted_delivery,
            plaintext_delivery,
            blank_delivery,
            encrypted_tool_output,
            compaction_trigger,
            unknown_item,
        ],
        base_instructions: BaseInstructions {
            text: String::new(),
            provenance: None,
        },
        ..Default::default()
    };
    let built = client
        .build_responses_request(
            &prompt,
            &test_model_info(),
            None,
            codex_protocol::config_types::ReasoningSummary::None,
            None,
            &test_responses_metadata_for_client(
                &client,
                None,
                format!("{}:0", client.state.thread_id),
                None,
                TestCodexResponsesRequestKind::Turn,
            ),
            false,
        )
        .expect("build Responses request");
    let body = serde_json::to_value(built).expect("serialize request");
    let input = body["input"].as_array().expect("input array");

    assert_eq!(input.len(), 2);
    assert_eq!(input[0]["type"], "agent_message");
    assert_eq!(input[0]["author"], "/root/restart");
    assert_eq!(input[0]["recipient"], "/root");
    assert!(input[0].get("id").is_none());
    assert!(
        input[0]
            .get("internal_chat_message_metadata_passthrough")
            .is_none()
    );
    assert_eq!(
        input[0]["content"],
        json!([{
            "type": "input_text",
            "text": "Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/restart\nPayload:\nRestart check finished."
        }])
    );
    assert_eq!(input[1]["type"], "function_call_output");
    assert_eq!(input[1]["call_id"], "call_1");
    assert_eq!(
        input[1]["output"],
        "The previous provider encrypted this tool result."
    );
    assert!(!body["input"].to_string().contains("encrypted_content"));
    assert_eq!(prompt.input.len(), 6);
}
