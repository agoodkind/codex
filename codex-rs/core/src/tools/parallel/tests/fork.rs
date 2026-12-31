use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_queued_call_stays_cancelled_after_switching_back() -> anyhow::Result<()> {
    use crate::state::TurnKind;
    use codex_protocol::config_types::ModeKind;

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
    for mode in [ModeKind::Plan, ModeKind::Default] {
        session
            .switch_collaboration_mode(&turn.sub_id, mode, None)
            .await?;
    }
    drop(held);
    let result = waiting.await?;
    assert_eq!(
        result.item,
        ResponseInputItem::FunctionCallOutput {
            call_id: "waiting".into(),
            output: FunctionCallOutputPayload::from_text(
                "aborted before dispatch: the collaboration mode changed before the tool started"
                    .into()
            ),
        }
        .into()
    );
    finish.notify_one();
    Ok(())
}
