//! [ag] Exercise a worker connection across two changes of owner.
use super::*;
use crate::unified_exec::UnifiedExecProcess;
use crate::unified_exec::process::OutputBuffers;
use pretty_assertions::assert_eq;

#[tokio::test(start_paused = true)]
async fn ag_live_launch_yields_pending_output_after_one_write() -> Result<()> {
    use crate::unified_exec::{
        CommandUpdates, ProcessEntry, TerminalPermissions, TerminalSandboxSource,
        UnifiedExecContext, WriteStdinRequest,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::time::Instant;
    use tokio_util::sync::CancellationToken;

    let (session, turn, _events) = crate::session::tests::make_session_and_context_with_rx().await;
    let manager = &session.services.unified_exec_manager;
    let context = UnifiedExecContext::new(
        Arc::clone(&session),
        crate::session::step_context::StepContext::for_test(Arc::clone(&turn)),
        CancellationToken::new(),
        "call".to_string(),
    );
    let environment = turn.initial_environments.resolve_env(None).unwrap();
    let (left, right) = UnixStream::pair()?;
    let mut peer = Link::new(left);
    let dir = tempfile::tempdir()?;
    std::fs::File::create_new(dir.path().join("lease"))?;
    let ticket = Ticket {
        path: dir.path().join("io"),
        nonce: Uuid::new_v4(),
        generation: Some(0),
        guard: None,
        sequence: 0,
        turn: turn.sub_id.clone(),
        sandbox: Some(SandboxType::None),
        started_ms: 0,
    };
    let process = Arc::new(UnifiedExecProcess::from_worker(ticket, Link::new(right), None).await?);
    process.mark_managed();
    let process_id = manager.allocate_process_id().await;
    let starting = Arc::new(AtomicBool::new(true));
    manager.process_store.lock().await.processes.insert(
        process_id,
        ProcessEntry {
            process: Arc::clone(&process),
            plugin_metrics_sidecar: None,
            call_id: "call".to_string(),
            process_id,
            cwd: environment.cwd().clone(),
            initial_exec_command_active: Arc::clone(&starting),
            hook_command: "command".to_string(),
            tty: true,
            environment_id: environment.selection.environment_id.clone(),
            permissions: TerminalPermissions::for_launch(
                environment,
                &turn,
                TerminalSandboxSource::Native,
                crate::sandboxing::SandboxPermissions::UseDefault,
                None,
                None,
            ),
            network_approval: None,
            session: Arc::downgrade(&session),
            last_used: Instant::now(),
        },
    );
    let updates = turn.extension_data.get_or_init(CommandUpdates::default);
    // An earlier aborted update must not shorten the initial collection.
    updates.request(&Arc::new(()));
    send(
        &mut peer.writer,
        &Event::Output {
            sequence: 1,
            data: b"first".to_vec(),
        },
    )
    .await?;
    assert!(matches!(
        receive(&mut peer.reader).await?,
        Request::Consumed(1)
    ));
    let start = Instant::now();
    let collect = manager.collect_command_output(
        &context,
        process_id,
        &process,
        None,
        start + Duration::from_secs(30),
    );
    tokio::pin!(collect);
    assert!(futures::poll!(&mut collect).is_pending());
    assert!(!manager.begin_command_transfer().await);
    let first_owner = Arc::new(());
    updates.request(&first_owner);
    assert_eq!(collect.await.to_bytes(), b"first");
    assert_eq!(Instant::now(), start);
    starting.store(false, Ordering::Release);
    drop(first_owner);
    assert!(manager.begin_command_transfer().await);
    let terminal = manager.resolve_terminal(process_id).await?;
    let poll = manager.write_stdin(
        &context,
        WriteStdinRequest {
            terminal: &terminal,
            input: "once\n",
            yield_time_ms: 30_000,
            max_output_tokens: None,
            truncation_policy: context
                .step_context
                .turn
                .model_info()
                .truncation_policy
                .into(),
            interaction_event: None,
        },
    );
    tokio::pin!(poll);
    let second_owner = Arc::new(());
    let worker = async {
        let Request::Write(data) = receive(&mut peer.reader).await? else {
            anyhow::bail!("Missing input")
        };
        assert_eq!(data, b"once\n");
        updates.request(&second_owner);
        assert!(manager.capture_completed().await.is_none());
        send(
            &mut peer.writer,
            &Event::Output {
                sequence: 2,
                data: b"second".to_vec(),
            },
        )
        .await?;
        assert!(matches!(
            receive(&mut peer.reader).await?,
            Request::Consumed(2)
        ));
        send(&mut peer.writer, &Event::Reply(true)).await?;
        anyhow::Ok(())
    };
    let (response, sent) = tokio::join!(&mut poll, worker);
    sent?;
    let response = response?;
    assert_eq!(response.process_id, Some(process_id));
    assert_eq!(response.exit_code, None);
    assert_eq!(response.raw_output.text, "second");
    assert_eq!(response.wall_time, Duration::ZERO);
    send(
        &mut peer.writer,
        &Event::Output {
            sequence: 3,
            data: b"later".to_vec(),
        },
    )
    .await?;
    assert!(matches!(
        receive(&mut peer.reader).await?,
        Request::Consumed(3)
    ));
    let captured = manager.capture_completed().await.unwrap();
    assert_eq!(captured.len(), 1);
    assert!(captured[0].is_live());
    assert_eq!(
        process
            .output_handles()
            .output_buffer
            .lock()
            .await
            .pending
            .to_bytes(),
        b"later"
    );
    manager
        .reserve_completed_commands()
        .unwrap()
        .commit_transfer();
    assert!(peer.reader.next_line().await?.is_none());
    Ok(())
}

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
