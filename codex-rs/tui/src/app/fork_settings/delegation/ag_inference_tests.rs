use crate::app::test_support::make_test_app;
use crate::app_event::AppEvent;
use crate::app_event_sender::AppEventSender;
use codex_app_server_client::AppServerEvent;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ServerNotification;
use codex_app_server_protocol::ThreadSource;
use codex_app_server_protocol::ThreadUnsubscribeParams;
use codex_app_server_protocol::ThreadUnsubscribeResponse;
use codex_app_server_protocol::ThreadUnsubscribeStatus;
use color_eyre::eyre::Result;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
async fn ag_team_setup_cancels_and_unsubscribes_an_isolated_thread_before_starting_a_turn()
-> Result<()> {
    crate::boxed_future!(check_setup_cancellation()).await
}

async fn check_setup_cancellation() -> Result<()> {
    let mut app = crate::boxed_future!(make_test_app()).await;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    let (tx, mut events) = mpsc::unbounded_channel();
    app.app_event_tx = AppEventSender::new(tx);
    let request_id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    app.run_setup_request(
        &server,
        request_id,
        "Suggest a team.".to_string(),
        json!({ "type": "object" }),
        cancel.clone(),
    );

    let (started_id, backend_id, thread_id, run) =
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await? {
            Some(AppEvent::TeamSetupStarted {
                id,
                backend_id,
                thread_id,
                run,
            }) => (id, backend_id, thread_id, run),
            other => panic!("Expected a team setup thread, got {other:?}"),
        };
    assert_eq!(started_id, request_id);
    assert_eq!(backend_id, server.backend_id());

    let thread = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = server.next_event().await.expect("temporary thread event");
            if let AppServerEvent::ServerNotification(notification) = event.event
                && let ServerNotification::ThreadStarted(started) = *notification
                && started.thread.id == thread_id.to_string()
            {
                break started.thread;
            }
        }
    })
    .await?;
    assert!(thread.ephemeral);
    assert_eq!(
        thread.thread_source,
        Some(ThreadSource::Feature("team_setup".to_string()))
    );

    cancel.cancel();
    drop(run);
    match tokio::time::timeout(Duration::from_secs(5), events.recv()).await? {
        Some(AppEvent::TeamSetupFinished {
            id,
            thread_id: finished_id,
            result,
            ..
        }) => {
            assert_eq!(id, request_id);
            assert_eq!(finished_id, Some(thread_id));
            assert_eq!(result, Err("Team setup request canceled.".to_string()));
        }
        other => panic!("Expected team setup to finish, got {other:?}"),
    }
    let request_id = server.next_request_id();
    let unsubscribe: ThreadUnsubscribeResponse = server
        .request_handle()
        .request_typed(ClientRequest::ThreadUnsubscribe {
            request_id,
            params: ThreadUnsubscribeParams {
                thread_id: thread_id.to_string(),
            },
        })
        .await?;
    assert!(matches!(
        unsubscribe.status,
        ThreadUnsubscribeStatus::NotSubscribed | ThreadUnsubscribeStatus::NotLoaded
    ));
    server.shutdown().await?;
    Ok(())
}
