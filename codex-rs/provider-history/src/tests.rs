use super::*;
use serde_json::json;

#[test]
fn ag_compaction_keeps_local_reasoning_and_the_current_trigger() -> Result<()> {
    let reasoning: ResponseItem = serde_json::from_value(json!({
        "type": "reasoning", "id": "rs_current", "summary": [], "encrypted_content": "current"
    }))
    .expect("parse the current provider's reasoning");
    let inherited: ResponseItem = serde_json::from_value(json!({
        "type": "reasoning", "id": "rs_old", "summary": [], "encrypted_content": "old"
    }))
    .expect("parse inherited reasoning");
    let outputs = LocalOutputs::default();
    outputs.remember(reasoning.id().expect("reasoning ID"));
    let trigger = ResponseItem::CompactionTrigger {};
    let mut input = vec![
        inherited,
        trigger.clone(),
        reasoning.clone(),
        trigger.clone(),
    ];
    RequestFilter {
        lite: false,
        compaction_v2: true,
        instruction_kinds: ["base", "tools"],
    }
    .apply(&mut input, &outputs)?;
    assert_eq!(input, vec![reasoning, trigger]);
    Ok(())
}
