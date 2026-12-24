// [ag] Check that one installer handles each release.
use super::*;
use crate::update_loop::fork::RELEASE_REQUEST;
use crate::update_loop::fork::delegate;
use anyhow::Context;
use pretty_assertions::assert_eq;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn ag_running_updater_installs_releases_that_terminals_find() -> anyhow::Result<()> {
    let home = TempDir::new()?;
    let (daemon, release) = scheduled_update_daemon(&home)?;
    // A terminal installs the release if no background process can.
    assert!(!delegate(&daemon, &release, "1.0.0+ag.2", false).await?);
    assert!(!delegate(&daemon, &release, "1.0.0+ag.2", true).await?);

    let settings = crate::settings::DaemonSettings::default();
    let updater = crate::backend::pid_update_loop_backend(daemon.backend_paths(&settings));
    let socket = daemon.manual_update_socket_path();
    codex_uds::prepare_private_socket_directory(socket.parent().context("socket parent")?).await?;
    let mut listener = codex_uds::UnixListener::bind(&socket).await?;
    updater.start().await?;
    let result = async {
        assert!(delegate(&daemon, &release, "1.0.0+ag.2", false).await?);
        let mut request = [0; 7];
        listener.accept().await?.read_exact(&mut request).await?;
        assert_eq!(&request, RELEASE_REQUEST);
        // The updater is current. Only the CLI still needs this release.
        assert!(!delegate(&daemon, &release, "1.0.0+ag.1", false).await?);

        let output = UpdateOutput {
            status: UpdateStatus::Updated,
            managed_codex_path: daemon.managed_codex_bin.clone(),
            installed_version: None,
            running_version: None,
            message: String::new(),
        };
        let reply = serde_json::to_vec(&Ok::<_, String>(output))?;
        let server = async {
            let mut connection = listener.accept().await?;
            connection.read_exact(&mut request).await?;
            connection.write_all(&reply).await?;
            anyhow::Ok(())
        };
        let (delegated, served) =
            tokio::join!(delegate(&daemon, &release, "1.0.0+ag.2", true), server);
        served?;
        assert!(delegated?);
        assert_eq!(&request, b"update\n");
        anyhow::Ok(())
    }
    .await;
    updater.stop().await?;
    result?;

    // A terminal must not replace the package after someone disables automatic updates.
    std::fs::write(
        &daemon.settings_file,
        r#"{"updater":{"autoUpdateEnabled":false}}"#,
    )?;
    assert!(delegate(&daemon, &release, "1.0.0+ag.2", false).await?);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_new_release_request_advances_the_check_but_keeps_retry_delays() -> anyhow::Result<()> {
    struct Checks(tokio::sync::mpsc::Sender<tokio::sync::oneshot::Sender<anyhow::Result<Vec<u8>>>>);
    impl InstallerHttp for Checks {
        async fn get(&self, _: &str) -> anyhow::Result<InstallerResponse> {
            panic!("A fork release must not use the standalone installer")
        }
        async fn manifest(&self, _manual: bool) -> anyhow::Result<Vec<u8>> {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.0.send(tx).await?;
            rx.await?
        }
    }
    let home = TempDir::new()?;
    let (daemon, _) = scheduled_update_daemon(&home)?;
    let identity = executable_identity(&daemon.managed_codex_bin).await?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let http = Checks(tx);
    let scheduler = crate::update_loop::run_with_http(&http, &daemon, &identity, None);
    tokio::pin!(scheduler);
    let client = async {
        let path = daemon.manual_update_socket_path();
        let scheduled = rx.recv().await.context("Missing scheduled check")?;
        let mut socket = codex_uds::UnixStream::connect(&path).await?;
        socket.write_all(RELEASE_REQUEST).await?;
        let start = tokio::time::Instant::now();
        assert!(scheduled.send(current_fork_manifest()).is_ok());
        let requested = rx.recv().await.context("Missing requested check")?;
        assert!(start.elapsed() < Duration::from_secs(60));

        let mut socket = codex_uds::UnixStream::connect(&path).await?;
        socket.write_all(RELEASE_REQUEST).await?;
        let start = tokio::time::Instant::now();
        let timeout =
            crate::fork_release::RequestFailure::from(ureq::Error::Timeout(ureq::Timeout::Global));
        assert!(requested.send(Err(timeout.into())).is_ok());
        let _retry = rx.recv().await.context("Missing retry")?;
        assert!(start.elapsed() >= Duration::from_secs(60));
        anyhow::Ok(())
    };
    tokio::select! {
        result = &mut scheduler => panic!("Updater stopped before the request: {result:?}"),
        result = client => result,
    }
}
