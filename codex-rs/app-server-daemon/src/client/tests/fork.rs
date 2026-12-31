use super::*;
use pretty_assertions::assert_eq;

// [ag] Check that both the server and updater agree to restart.
#[tokio::test]
async fn ag_idle_restart_requires_server_and_updater_agreement() {
    use codex_app_server_transport as transport;
    let home = tempfile::tempdir().unwrap();
    let (socket, mut events, acceptor) = control_socket(home.path()).await;
    for idle in [false, true] {
        let answer = async {
            let Some(transport::TransportEvent::DaemonShutdownIfIdle {
                reply,
                acknowledged,
            }) = events.recv().await
            else {
                panic!("expected an idle shutdown request");
            };
            reply.send(idle).unwrap();
            acknowledged.await.is_ok()
        };
        let (result, confirmed) = tokio::join!(
            super::super::request_idle_shutdown(socket.as_path(), std::process::id()),
            answer
        );
        assert_eq!((result.unwrap(), confirmed), (idle, idle));
    }
    acceptor.abort();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn ag_update_requires_confirmation_after_active_turns_finish() {
    use codex_app_server_transport::TransportEvent;
    let home = tempfile::tempdir().unwrap();
    let (socket, mut events, acceptor) = control_socket(home.path()).await;
    let pid = std::process::id();
    let canceled = async {
        let Some(TransportEvent::DaemonUpdate {
            ready,
            acknowledged,
        }) = events.recv().await
        else {
            panic!("Expected a scheduled update");
        };
        drop(acknowledged);
        ready.send(()).unwrap();
    };
    let confirm_canceled = async {
        let request = super::super::wait_for_update(socket.as_path(), pid)
            .await
            .unwrap();
        assert!(request.confirm().await.is_err());
    };
    tokio::join!(canceled, confirm_canceled);
    for confirm in [false, true] {
        let server = async {
            let Some(TransportEvent::DaemonUpdate {
                ready,
                acknowledged,
            }) = events.recv().await
            else {
                panic!("Expected a scheduled update");
            };
            ready.send(()).unwrap();
            acknowledged.await.is_ok()
        };
        let updater = async {
            let request = super::super::wait_for_update(socket.as_path(), pid)
                .await
                .unwrap();
            if confirm {
                request.confirm().await.unwrap();
            }
        };
        let (confirmed, ()) = tokio::join!(server, updater);
        assert_eq!(confirmed, confirm);
    }
    let mut waiting = Box::pin(super::super::wait_for_update(socket.as_path(), pid));
    let event = tokio::select! {
        _ = &mut waiting => panic!("The server still has active turns"),
        event = events.recv() => event,
    };
    let Some(TransportEvent::DaemonUpdate {
        ready,
        acknowledged,
    }) = event
    else {
        panic!("Expected a scheduled update");
    };
    drop(waiting);
    assert!(acknowledged.await.is_err());
    assert!(ready.send(()).is_err());
    acceptor.abort();
}

// [ag] Only an idle daemon can authorize an immediate restart.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn ag_prepares_idle_restart_and_leaves_busy_server_running() {
    use codex_app_server_transport::TransportEvent;
    let home = tempfile::tempdir().unwrap();
    let (socket, mut events, acceptor) = control_socket(home.path()).await;
    for available in [false, true] {
        let server = async {
            let Some(TransportEvent::PrepareUpdate { idle, confirm }) = events.recv().await else {
                panic!("Expected a request for daemon availability");
            };
            idle.send(available).unwrap();
            confirm.await.is_ok()
        };
        let updater = async {
            let request = super::super::UpdateRequest::prepare(&socket, std::process::id())
                .await
                .unwrap();
            assert_eq!(request.is_some(), available);
            if let Some(request) = request {
                request.confirm().await.unwrap();
            }
        };
        let (confirmed, ()) = tokio::join!(server, updater);
        assert_eq!(confirmed, available);
    }
    acceptor.abort();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn ag_promote_sends_pid_to_successor_socket() {
    use codex_app_server_transport::TransportEvent;
    let home = tempfile::tempdir().unwrap();
    let (socket, mut events, acceptor) = control_socket(home.path()).await;
    let pid = std::process::id();
    let promote = async {
        let Some(TransportEvent::Successor { command, reply }) = events.recv().await else {
            panic!("Expected a promotion request");
        };
        assert_eq!(command, format!("promote:{pid}"));
        reply.send("promoted".to_string()).unwrap();
    };
    let ((), result) = tokio::join!(promote, super::super::UpdateRequest::promote(&socket, pid));
    result.unwrap();
    acceptor.abort();
}
