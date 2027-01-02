use super::slow_user_shell_command;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::Op;
use core_test_support::responses::ev_assistant_message;
use core_test_support::responses::ev_completed;
use core_test_support::responses::ev_response_created;
use core_test_support::responses::mount_sse_once;
use core_test_support::responses::sse;
use core_test_support::responses::start_mock_server;
use core_test_support::test_codex::test_codex;
use core_test_support::wait_for_event;
use core_test_support::wait_for_event_match;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_shell_result_prompts_the_agent_once() -> anyhow::Result<()> {
    for (command, code, output) in [
        ("echo shell-result", 0, "shell-result"),
        ("exit 7", 7, ""),
        ("exit 0", 0, ""),
    ] {
        let server = start_mock_server().await;
        let test = test_codex().build(&server).await?;
        let mock = mount_sse_once(
            &server,
            sse(vec![
                ev_response_created("response"),
                ev_assistant_message("message", "received"),
                ev_completed("response"),
            ]),
        )
        .await;
        test.codex
            .submit(Op::RunUserShellCommandAndRespond {
                command: command.to_string(),
                timeout_ms: None,
            })
            .await?;
        let completed = wait_for_event_match(&test.codex, |event| match event {
            EventMsg::TurnComplete(event) => Some(event.clone()),
            _ => None,
        })
        .await;
        assert_eq!(completed.last_agent_message.as_deref(), Some("received"));
        let request = mock.single_request();
        let results = request
            .message_input_texts("user")
            .into_iter()
            .filter(|text| text.contains("<user_shell_command>"))
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 1);
        assert!(results[0].contains(&format!("<command>\n{command}\n</command>")));
        assert!(results[0].contains(&format!("Exit code: {code}\n")));
        assert!(results[0].contains(&format!("Output:\n{output}")));
    }
    Ok(())
}

#[tokio::test]
async fn ag_interrupted_shell_does_not_prompt_the_agent() -> anyhow::Result<()> {
    let server = start_mock_server().await;
    let test = test_codex().build(&server).await?;
    test.codex
        .submit(Op::RunUserShellCommandAndRespond {
            command: slow_user_shell_command().to_string(),
            timeout_ms: None,
        })
        .await?;
    wait_for_event(&test.codex, |event| {
        matches!(event, EventMsg::ExecCommandBegin(_))
    })
    .await;
    test.codex.submit(Op::Interrupt).await?;
    wait_for_event(&test.codex, |event| {
        matches!(event, EventMsg::TurnAborted(_))
    })
    .await;
    let requests = server.received_requests().await.unwrap();
    assert!(
        !requests
            .iter()
            .any(|r| r.url.path().ends_with("/responses"))
    );
    Ok(())
}
