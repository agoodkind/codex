use super::*;
use crate::RolloutConfig;
use crate::RolloutRecorder;
use crate::RolloutRecorderParams;
use codex_protocol::ThreadId;
use codex_utils_absolute_path::test_support::PathExt;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::fs;
use std::io::Cursor;
use tempfile::TempDir;

#[tokio::test]
async fn ag_recovery_metadata_stays_on_the_original_turn_start() -> anyhow::Result<()> {
    let home = TempDir::new()?;
    let config = RolloutConfig {
        codex_home: home.path().to_path_buf(),
        sqlite: codex_state::SqliteConfig::new_for_testing(home.path().abs()),
        cwd: home.path().to_path_buf(),
        model_provider_id: "test-provider".into(),
        generate_memories: false,
    };
    let id = ThreadId::new();
    let file = |id: ThreadId| {
        home.path()
            .join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl"))
    };
    let path = file(id);
    fs::File::create(&path)?;
    let recorder =
        RolloutRecorder::new(&config, RolloutRecorderParams::resume(path.clone())).await?;
    let start = serde_json::from_value(json!({
        "type":"event_msg","payload":{"type":"task_started","turn_id":"original"}
    }))?;
    let record = json!({"thread_id":id,"turn_id":"original","writer":"managed"});
    with_record(record.clone(), async {
        recorder.record_canonical_items(&[start]).await.unwrap();
    })
    .await;
    recorder.flush().await?;
    assert_eq!(latest(&path).await?, None);
    let jsonl = fs::read_to_string(&path)?;
    assert_eq!(jsonl.lines().count(), 1);
    assert!(
        crate::parse_rollout_line(jsonl.trim())?
            .item
            .event_msg()
            .is_some()
    );
    let context = json!({"type":"turn_context","payload":{"turn_id":"original"}});
    let input = json!({"type":"response_item","payload":{
        "type":"message","role":"user","internal_chat_message_metadata_passthrough":{"turn_id":"original"}
    }});
    let large = json!({"type":"response_item","payload":{"type":"function_call_output","output":"x".repeat(150_000)}});
    fs::write(&path, format!("{jsonl}{context}\n{input}\n{large}\n"))?;
    assert_eq!(latest(&path).await?, Some(record));
    let fork = file(ThreadId::new());
    fs::copy(&path, &fork)?;
    assert_eq!(latest(&fork).await?, None);
    recorder.shutdown().await?;
    Ok(())
}

#[test]
fn ag_recovery_requires_the_latest_unfinished_turn_with_its_own_input() -> io::Result<()> {
    let begin = json!({"type":"event_msg","payload":{
        "type":"task_started","turn_id":"one","turn_attribution":{"turn_trigger":"daemon_recovery"}
    },"daemon_recovery":{"thread_id":"thread","turn_id":"one"}});
    let context = json!({"type":"turn_context","payload":{"turn_id":"one"}});
    let input = json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Continue"}]}});
    let active = format!("{begin}\n{context}\n{input}\n");
    let read = |content: String| scan(Cursor::new(content.into_bytes()), "thread");
    assert_eq!(read(format!("{begin}\n{input}"))?, None);
    assert_eq!(read(format!("{begin}\n{context}"))?, None);
    assert_eq!(
        read(active.clone())?,
        Some(begin["daemon_recovery"].clone())
    );
    for (kind, id) in [
        ("turn_aborted", "one"),
        ("task_complete", "one"),
        ("task_started", "two"),
    ] {
        let event = json!({"type":"event_msg","payload":{"type":kind,"turn_id":id}});
        assert_eq!(read(format!("{active}{event}"))?, None);
    }
    let late_abort =
        json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"older"}});
    assert!(read(format!("{active}{late_abort}"))?.is_some());
    let mut transferred = begin.clone();
    transferred["daemon_recovery"]["writer"] = json!("replacement");
    assert_eq!(
        read(format!("{active}{transferred}\n{context}\n"))?,
        Some(transferred["daemon_recovery"].clone())
    );
    let abort = json!({"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"one"}});
    assert_eq!(read(format!("{active}{abort}\n{transferred}\n"))?, None);
    assert_eq!(read(format!("{active}{{"))?, None);
    Ok(())
}
