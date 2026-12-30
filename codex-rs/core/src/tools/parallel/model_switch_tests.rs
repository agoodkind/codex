//! [ag] A queued tool belongs to the reply that requested it.

use super::*;
use crate::state::TurnKind;
use crate::turn_diff_tracker::TurnDiffTracker;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::openai_models::ReasoningEffort;
use codex_protocol::protocol::ThreadSettingsOverrides;
use codex_tools::ToolName;
use pretty_assertions::assert_eq;
use tokio::sync::Notify;

#[tokio::test]
async fn ag_model_switch_denies_unstarted_tools_from_the_old_reply() -> anyhow::Result<()> {
    let (session, turn, _events) = crate::session::tests::make_session_and_context_with_rx().await;
    let finish = Arc::new(Notify::new());
    session
        .spawn_held_turn(Arc::clone(&turn), TurnKind::Regular, Arc::clone(&finish))
        .await;
    let step = session
        .capture_step_context(Arc::clone(&turn), &CancellationToken::new())
        .await?;
    let runtime = ToolCallRuntime::new(
        Arc::clone(&session),
        step,
        Arc::new(tokio::sync::Mutex::new(TurnDiffTracker::new())),
    );
    let lock = Arc::clone(&runtime.parallel_execution);
    let held = lock.write().await;
    let call = ToolCall {
        tool_name: ToolName::plain("update_plan"),
        call_id: "waiting".into(),
        payload: ToolPayload::Function {
            arguments: r#"{"plan":[]}"#.into(),
        },
        encrypted_function_args: None,
        native_call: None,
    };
    let waiting = runtime.handle_tool_call(call, CancellationToken::new());
    for effort in [ReasoningEffort::High, ReasoningEffort::Medium] {
        let settings = ThreadSettingsOverrides {
            effort: Some(Some(effort)),
            ..Default::default()
        };
        session
            .switch_turn_model(&turn.sub_id, settings.into())
            .await?;
    }
    drop(held);
    let result = waiting.await?;
    finish.notify_one();
    assert_eq!(result.item, ResponseInputItem::FunctionCallOutput {
        call_id: "waiting".into(),
        output: FunctionCallOutputPayload::from_text("aborted before dispatch: the operator changed model settings before the tool started".into()),
    }.into());
    Ok(())
}
