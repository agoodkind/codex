//! [ag] Exercise the V2 interrupt tool while the worker still owns its slot.
use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_interrupt_releases_the_only_worker_slot_before_replacement() -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = start_mock_server().await;
    let gate = Arc::new(AbortGate::default());
    let mut extensions = ExtensionRegistryBuilder::new();
    extensions.turn_lifecycle_contributor(gate.clone());
    let test = one_worker_slot(extensions)
        .with_model_info_override("gpt-5.6-sol", |model| {
            model.multi_agent_version = Some(MultiAgentVersion::V2);
            model.tool_mode = Some(codex_protocol::openai_models::ToolMode::Direct);
        })
        .build_with_auto_env(&server)
        .await?;
    let mut created = test.thread_manager.subscribe_thread_created();
    let call = async |id, tool, args| {
        let mock = mount_root_collaboration_call(&server, id, id, tool, args).await;
        test.submit_turn(id).await?;
        mock.function_call_output_text(id)
            .context("parent tool output")
    };
    mount_sse_once_match(
        &server,
        |r: &wiremock::Request| {
            body_contains(r, FIRST_TASK) && !has_function_call_output(r, "first")
        },
        sse(vec![
            ev_function_call_with_namespace(
                "waiting",
                MULTI_AGENT_V2_NAMESPACE,
                "wait_agent",
                "{}",
            ),
            ev_completed("waiting"),
        ]),
    )
    .await;
    call(
        "first",
        "spawn_agent",
        json!({"task_name":"first","message":FIRST_TASK,"fork_turns":"none"}),
    )
    .await?;
    let first = test
        .thread_manager
        .get_thread(created.recv().await?)
        .await?;
    wait_for_event(
        &first,
        |event| matches!(event, EventMsg::ItemStarted(item) if item.item.id() == "waiting"),
    )
    .await;
    let interrupt = call("interrupt", "interrupt_agent", json!({"target":"first"}));
    tokio::pin!(interrupt);
    tokio::select! {
        result = &mut interrupt => panic!("interrupt returned before abort completed: {result:?}"),
        () = gate.entered.notified() => {}
    }
    assert!(futures::poll!(interrupt.as_mut()).is_pending());
    gate.release.notify_one();
    let previous: serde_json::Value = serde_json::from_str(&interrupt.await?)?;
    assert_eq!(previous["previous_status"], "running");
    mount_completed_worker(&server, SECOND_TASK, "second").await;
    let result = call(
        "second",
        "spawn_agent",
        json!({"task_name":"second","message":SECOND_TASK,"fork_turns":"none"}),
    )
    .await?;
    assert!(result.contains("/root/second"), "{result}");
    let second = test
        .thread_manager
        .get_thread(created.recv().await?)
        .await?;
    core_test_support::wait_for_successful_turn(&second).await;
    test.codex.shutdown_and_wait().await?;
    Ok(())
}
