//! [ag] Exercise a worker connection across two changes of owner.
use super::*;
use crate::unified_exec::UnifiedExecProcess;
use crate::unified_exec::process::OutputBuffers;
use pretty_assertions::assert_eq;

#[tokio::test(start_paused = true)]
async fn ag_terminal_transfer_defers_receipts_until_commit() -> Result<()> {
    let mut ticket = Ticket {
        path: PathBuf::new(),
        nonce: Uuid::new_v4(),
        generation: Some(0),
        guard: None,
        sequence: 0,
        turn: "turn".into(),
        sandbox: Some(SandboxType::None),
        started_ms: 0,
    };
    let mut saved = OutputBuffers::default();
    for sequence in 1..=3 {
        let (left, right) = UnixStream::pair()?;
        let mut peer = Link::new(left);
        let process =
            UnifiedExecProcess::from_worker(ticket, Link::new(right), Some(saved)).await?;
        process.mark_managed();
        let worker = process.worker().unwrap();
        send(
            &mut peer.writer,
            &Event::Output {
                sequence,
                data: vec![sequence as u8],
            },
        )
        .await?;
        let mut output = process.output_receiver();
        assert!(matches!(
            output.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        worker.activated.cancel();
        assert_eq!(output.recv().await?, vec![sequence as u8]);
        let Request::Consumed(receipt) = receive(&mut peer.reader).await? else {
            anyhow::bail!("Missing output receipt")
        };
        assert_eq!(receipt, sequence);
        assert_eq!(
            process
                .output_handles()
                .output_buffer
                .lock()
                .await
                .pending
                .to_bytes(),
            (1..=sequence as u8).collect::<Vec<_>>()
        );
        if sequence == 3 {
            send(&mut peer.writer, &Event::Exit(17)).await?;
            assert!(matches!(
                receive(&mut peer.reader).await?,
                Request::ExitReceipt
            ));
            process.wait_for_exit().await;
            assert_eq!(process.exit_code(), Some(17));
            return Ok(());
        }
        let guard = worker.ticket.lock().await;
        worker.detached.cancel();
        ticket = guard.clone();
        saved = std::mem::take(&mut *process.output_handles().output_buffer.lock().await);
        process.output_handles().output_closed.cancelled().await;
        assert!(peer.reader.next_line().await?.is_none());
    }
    unreachable!()
}
