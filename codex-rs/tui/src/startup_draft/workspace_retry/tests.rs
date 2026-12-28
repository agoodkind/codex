use super::read_account;
use crate::LoaderOverrides;
use crate::app_server_session::AppServerSession;
use crate::app_server_session::ThreadParamsMode;
use crate::backend_id::BackendId;
use crate::custom_terminal::test_support::RENDERED_FRAMES;
use crate::get_login_status;
use crate::legacy_core::config::ConfigBuilder;
use crate::startup_draft::StartupCancelled;
use crate::startup_draft::StartupDraftInitialScreen;
use crate::startup_draft::StartupDraftSessionAction;
use crate::startup_draft::tests::quiet_startup_test_pump;
use crate::tui::TuiEvent;
use crate::tui::test_support::make_test_tui;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudClient;
use codex_app_server_client::TypedRequestError;
use codex_app_server_protocol::JSONRPCErrorError;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::timeout;
use tokio_stream::wrappers::UnboundedReceiverStream;

fn failure(reason: &str, delay: u64) -> JSONRPCErrorError {
    JSONRPCErrorError {
        code: -32603,
        message: "workspace routing discovery failed".into(),
        data: Some(json!({"reason": reason, "retryAfterMs": delay})),
    }
}

fn waiting(frame: &ratatui::buffer::Buffer) -> bool {
    frame
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect::<String>()
        .contains("Waiting for network")
}

#[tokio::test]
async fn ag_resume_waits_for_network_and_preserves_the_draft() -> color_eyre::Result<()> {
    let home = tempfile::tempdir()?;
    let config = ConfigBuilder::default()
        .loader_overrides(LoaderOverrides::without_managed_config_for_tests())
        .codex_home(home.path().to_path_buf())
        .build()
        .await?;
    tokio::time::pause();
    let (client, mut commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Cloud,
    );
    let mut tui = make_test_tui()?;
    let mut pump = quiet_startup_test_pump();
    pump.session_action = StartupDraftSessionAction::Resume;
    let (input, events) = unbounded_channel();
    pump.events = Box::pin(UnboundedReceiverStream::new(events));
    let (tx, mut frames) = unbounded_channel();
    let startup = pump.run_with_workspace_retry(&mut tui, get_login_status(&mut server, &config));
    let (result, ()) = tokio::join!(RENDERED_FRAMES.scope(tx, startup), async {
        let mut request = commands.recv().await.unwrap();
        for delay in [1000, 2000, 15_000, 15_000] {
            let start = tokio::time::Instant::now();
            request
                .response
                .send(Ok(Err(failure("workspaceNetworkUnavailable", delay))))
                .unwrap();
            if delay == 1000 {
                timeout(Duration::from_millis(100), async {
                    while !waiting(&frames.recv().await.unwrap()) {}
                })
                .await
                .expect("startup did not show the waiting message");
                input.send(TuiEvent::Paste("pending draft".into())).unwrap();
            }
            request = timeout(Duration::from_millis(delay + 10), commands.recv())
                .await
                .expect("startup did not retry account/read")
                .expect("the server stopped before the retry");
            assert!(start.elapsed() >= Duration::from_millis(delay));
        }
        request
            .response
            .send(Ok(Ok(json!({"account":null, "requiresOpenaiAuth":true}))))
            .unwrap();
    });
    let (_, account) = result??;
    assert!(account.requires_openai_auth);
    assert!(!waiting(tui.terminal.previous_buffer()));
    assert_eq!(pump.take_draft().text, "pending draft");
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_cancel_workspace_wait_before_the_next_check() -> color_eyre::Result<()> {
    let (client, mut commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Cloud,
    );
    let mut tui = make_test_tui()?;
    let mut pump = quiet_startup_test_pump();
    pump.initial_screen = StartupDraftInitialScreen::SessionPicker;
    let (input, events) = unbounded_channel();
    pump.events = Box::pin(UnboundedReceiverStream::new(events));
    let (tx, mut frames) = unbounded_channel();
    let startup = pump.run_with_workspace_retry(&mut tui, read_account(&mut server));
    let (result, ()) = tokio::join!(
        timeout(
            Duration::from_millis(100),
            RENDERED_FRAMES.scope(tx, startup)
        ),
        async {
            let request = commands.recv().await.unwrap();
            request
                .response
                .send(Ok(Err(failure("workspaceNetworkUnavailable", 1000))))
                .unwrap();
            assert!(waiting(&frames.recv().await.unwrap()));
            input
                .send(TuiEvent::Key(KeyEvent::new(
                    KeyCode::Char('c'),
                    KeyModifiers::CONTROL,
                )))
                .unwrap();
        }
    );
    assert!(StartupCancelled::matches(&result?.unwrap_err()));
    assert!(commands.is_empty());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_invalid_retry_advice_preserves_the_account_error() -> color_eyre::Result<()> {
    let (client, mut commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Cloud,
    );
    let mut tui = make_test_tui()?;
    let mut pump = quiet_startup_test_pump();
    for failure in [
        failure("workspaceNetworkUnavailable", 0),
        failure("workspaceNetworkUnavailable", 15_001),
        failure("governmentWorkspaceRequired", 1000),
    ] {
        let startup = pump.run_with_workspace_retry(&mut tui, read_account(&mut server));
        let (result, ()) = tokio::join!(timeout(Duration::from_millis(100), startup), async {
            commands
                .recv()
                .await
                .unwrap()
                .response
                .send(Ok(Err(failure.clone())))
                .unwrap();
        });
        let error = result??.unwrap_err();
        let Some(TypedRequestError::Server { source, .. }) = error.downcast_ref() else {
            panic!("expected the original account error");
        };
        assert_eq!(source, &failure);
    }
    Ok(())
}
