//! [ag] Keep a single executor connection open during changes of terminal owner.
use super::{Backend, Event, Link, Request, Ticket, receive, send, spawn_worker};
use anyhow::{Result, ensure};
use codex_exec_server::{
    ExecParams, ExecProcess, ExecStartOptions, ProcessSignal, TerminalConnection, WriteStatus,
};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use tokio::net::UnixListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(super) struct Launch {
    connection: TerminalConnection,
    params: ExecParams,
    turn: String,
}

pub(in crate::unified_exec) async fn start(
    connection: TerminalConnection,
    permit: codex_http_client::NetworkPermit,
    params: ExecParams,
    turn: String,
    cancel: Option<CancellationToken>,
) -> Result<(Ticket, Link)> {
    let mut link = spawn_worker(&[])?;
    let launch = Launch {
        connection,
        params,
        turn,
    };
    if cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
        anyhow::bail!("Remote launch canceled");
    }
    send(&mut link.writer, &Backend::Remote(Box::new(launch))).await?;
    super::guard::authorize(&mut link, permit).await?;
    let result = tokio::select! {
        biased;
        () = async { if let Some(token) = cancel { token.cancelled().await } else { std::future::pending().await } } => {
            anyhow::bail!("Remote launch canceled");
        }
        reply = receive::<std::result::Result<Ticket,String>>(&mut link.reader) => reply?,
    };
    let ticket = result.map_err(anyhow::Error::msg)?;
    send(&mut link.writer, &true).await?;
    Ok((ticket, link))
}

pub(super) async fn serve(mut link: Link, launch: Launch) -> Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("cx-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let lease = std::fs::File::create_new(dir.path().join("lease"))?;
    let path = dir.path().join("io");
    let listener = UnixListener::bind(&path)?;
    let watch = super::guard::Watch::start(&mut link).await?;
    let guard = watch.guard.clone();
    let revoked = watch.revoked();
    tokio::pin!(revoked);
    let backend = launch.connection.backend()?;
    let cancel = CancellationToken::new();
    let options = ExecStartOptions {
        network_policy_decider: None,
        cancel_before_start: Some(cancel.clone()),
    };
    let start = backend.start_with_options(launch.params, options);
    tokio::pin!(start);
    let started = tokio::select! {
        biased;
        _ = &mut revoked => {
            cancel.cancel();
            if let Ok(started) = start.await {
                started.process.abandon_start();
            }
            return Ok(())
        }
        _ = link.reader.next_line() => {
            cancel.cancel();
            if let Ok(started) = start.await {
                started.process.abandon_start();
            }
            return Ok(())
        }
        result = &mut start => match result {
            Ok(started) => started,
            Err(error) => {
                send(&mut link.writer, &std::result::Result::<Ticket,_>::Err(error.to_string())).await?;
                return Ok(())
            }
        }
    };
    let process = started.process;
    let mut ticket = Ticket {
        path,
        nonce: Uuid::new_v4(),
        generation: Some(0),
        guard: Some(guard),
        sequence: 0,
        turn: launch.turn,
        sandbox: started.sandbox_type,
        started_ms: chrono::Utc::now().timestamp_millis(),
    };
    if send(
        &mut link.writer,
        &std::result::Result::<_, String>::Ok(&ticket),
    )
    .await
    .is_err()
        || !matches!(receive::<bool>(&mut link.reader).await, Ok(true))
    {
        process.abandon_start();
        return Ok(());
    }
    let attached = async {
        let mut output = Output::default();
        loop {
            match exchange(
                &mut link,
                process.as_ref(),
                &mut ticket.sequence,
                &mut output,
            )
            .await
            {
                Ok(()) => return Ok(()),
                Err(_) => drop(link),
            }
            let Some(next) =
                super::reconnect(&listener, &lease, &mut ticket, &mut output.pending).await?
            else {
                process.terminate().await?;
                return Ok(());
            };
            link = next;
        }
    };
    tokio::select! {
        biased;
        _ = &mut revoked => {
            process.terminate().await?;
            anyhow::bail!("Network permission expired")
        }
        result = attached => result,
    }
}

#[derive(Default)]
struct Output {
    cursor: u64,
    pending: Option<Vec<u8>>,
    closed: Option<i32>,
    failure: Option<String>,
    denied: bool,
}

async fn exchange(
    link: &mut Link,
    process: &dyn ExecProcess,
    sequence: &mut u64,
    output: &mut Output,
) -> Result<()> {
    let mut sent = false;
    loop {
        if !sent {
            if let Some(data) = &output.pending {
                send(
                    &mut link.writer,
                    &Event::Output {
                        sequence: *sequence + 1,
                        data: data.clone(),
                    },
                )
                .await?;
                sent = true;
            } else if let Some(message) = &output.failure {
                send(&mut link.writer, &Event::Failed(message.clone())).await?;
                return Ok(());
            } else if let Some(code) = output.closed {
                if output.denied {
                    send(&mut link.writer, &Event::Denied).await?;
                }
                send(&mut link.writer, &Event::Exit(code)).await?;
                loop {
                    match receive::<Request>(&mut link.reader).await? {
                        Request::ExitReceipt | Request::Stop | Request::Graceful => return Ok(()),
                        _ => send(&mut link.writer, &Event::Reply(false)).await?,
                    }
                }
            }
        }
        tokio::select! {
            request = receive::<Request>(&mut link.reader) => {
                let ok = match request? {
                    Request::Consumed(n) => {
                        ensure!(sent && n == *sequence+1, "Unexpected remote output receipt");
                        *sequence = n;
                        output.pending = None;
                        sent = false;
                        continue
                    }
                    Request::Write(data) => process.write(data).await.is_ok_and(|r| r.status == WriteStatus::Accepted),
                    Request::Interrupt => process.signal(ProcessSignal::Interrupt).await.is_ok(),
                    Request::Stop => process.terminate().await.is_ok(),
                    Request::Graceful => process.terminate_gracefully().await.is_ok(),
                    Request::ExitReceipt => anyhow::bail!("Premature remote exit receipt"),
                };
                send(&mut link.writer,&Event::Reply(ok)).await?;
            }
            result = process.read(Some(output.cursor), Some(64 * 1024), Some(10_000)), if !sent => {
                let response = match result {
                    Ok(response) => response,
                    Err(err) => {
                        output.failure = Some(err.to_string());
                        continue;
                    }
                };
                let mut data = Vec::new();
                for chunk in response.chunks {
                    if chunk.seq > output.cursor {
                        data.extend(chunk.chunk.into_inner());
                    }
                }
                output.cursor = output.cursor.max(response.next_seq.saturating_sub(1));
                if !data.is_empty() {
                    output.pending = Some(data);
                }
                output.failure = response.failure;
                output.denied |= response.sandbox_denied;
                if response.closed {
                    output.closed = Some(response.exit_code.unwrap_or(-1));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unified_exec::process_tests::remote_start;
    use tokio::net::UnixStream;

    #[tokio::test(start_paused = true)]
    async fn ag_live_remote_command_keeps_output_until_receipt() -> Result<()> {
        let (started, mut cleanup) = remote_start(WriteStatus::Accepted, None, None);
        let mut output = Output {
            pending: Some(b"pending".to_vec()),
            closed: Some(23),
            ..Default::default()
        };
        let mut sequence = 0;
        for owner in 1..=3 {
            let (a, b) = UnixStream::pair()?;
            let mut worker = Link::new(a);
            let (result, observed) = tokio::join!(
                exchange(
                    &mut worker,
                    started.process.as_ref(),
                    &mut sequence,
                    &mut output
                ),
                async {
                    let mut peer = Link::new(b);
                    let Event::Output { sequence, data } = receive(&mut peer.reader).await? else {
                        anyhow::bail!("Missing remote output")
                    };
                    assert_eq!(sequence, 1);
                    assert_eq!(data, b"pending");
                    if owner == 3 {
                        send(&mut peer.writer, &Request::Consumed(sequence)).await?;
                        assert!(matches!(receive(&mut peer.reader).await?, Event::Exit(23)));
                        send(&mut peer.writer, &Request::ExitReceipt).await?;
                    }
                    anyhow::Ok(())
                }
            );
            observed?;
            assert_eq!(result.is_ok(), owner == 3);
        }
        assert!(cleanup.try_recv().is_err());
        assert_eq!(sequence, 1);
        Ok(())
    }
}
