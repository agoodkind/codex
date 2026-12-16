//! [ag] Reattach the existing command and publish its remaining output in the original turn.

use super::{CompletedCommand, ProcessEntry, WorkerSnapshot};
use crate::session::session::Session;
use crate::unified_exec::{UnifiedExecProcess, host, process::OutputBuffers};
use anyhow::{Context, Result};
use base64::Engine;
use codex_protocol::protocol::{
    Event, EventMsg, ExecCommandEndEvent, ExecCommandOutputDeltaEvent, ExecCommandSource,
    ExecCommandStatus, ExecOutputStream,
};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tokio::time::Instant;

impl WorkerSnapshot {
    pub(super) async fn restore(
        &self,
        command: &CompletedCommand,
        session: &Arc<Session>,
    ) -> Result<ProcessEntry> {
        let cwd = command
            .tool_cwd
            .clone()
            .context("Missing terminal directory")?;
        let decoder = base64::engine::general_purpose::STANDARD;
        let mut buffers = OutputBuffers::default();
        buffers.pending.push_chunk(&decoder.decode(&self.pending)?);
        buffers
            .transcript
            .push_chunk(&decoder.decode(&self.transcript)?);
        if let Some(guard) = &self.ticket.guard {
            let config = session.get_config().await;
            guard
                .register(
                    config
                        .application_network_policy
                        .acquire_for_unsupported_sdk()?,
                )
                .await?;
        }
        let link = host::attach(&self.ticket).await?;
        let process = Arc::new(
            UnifiedExecProcess::from_worker(self.ticket.clone(), link, Some(buffers)).await?,
        );
        process.mark_managed();
        let entry = ProcessEntry {
            process: Arc::clone(&process),
            plugin_metrics_sidecar: None,
            call_id: command.call_id.clone(),
            process_id: command.process_id,
            cwd: cwd.clone(),
            initial_exec_command_active: Arc::new(AtomicBool::new(false)),
            hook_command: command.hook_command.clone(),
            tty: self.tty,
            environment_id: command.environment_id.clone(),
            permissions: self.permissions.clone(),
            network_approval: None,
            session: Arc::downgrade(session),
            last_used: Instant::now(),
        };
        let turn_id = self.ticket.turn.clone();
        let process_id = entry.process_id;
        let call_id = entry.call_id.clone();
        let program = entry.hook_command.clone();
        let started_ms = self.ticket.started_ms;
        let mut chunks = process.output_receiver();
        let session = Arc::downgrade(session);
        let closed = process.output_handles().output_closed.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    result = chunks.recv() => {
                        let chunk = match result {
                            Ok(chunk) => chunk,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                                tracing::warn!(count, "Terminal display missed output chunks");
                                continue;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        };
                        let Some(session) = session.upgrade() else { return };
                        session.send_event_raw(Event {
                            id: turn_id.clone(),
                            msg: EventMsg::ExecCommandOutputDelta(ExecCommandOutputDeltaEvent {
                                call_id: call_id.clone(),
                                stream: ExecOutputStream::Stdout,
                                chunk,
                            }),
                        }).await;
                    }
                    () = closed.cancelled() => break,
                }
            }
            if process
                .worker()
                .is_some_and(|client| client.detached.is_cancelled())
            {
                return;
            }
            let Some(session) = session.upgrade() else {
                return;
            };
            let _interaction = process.interaction_lock().lock_owned().await;
            let buffer = process
                .output_handles()
                .output_buffer
                .lock()
                .await
                .transcript
                .to_bytes_with_omission_marker();
            let exit_code = process.exit_code().unwrap_or(-1);
            let end = ExecCommandEndEvent {
                call_id,
                process_id: Some(process_id.to_string()),
                turn_id: turn_id.clone(),
                completed_at_ms: chrono::Utc::now().timestamp_millis(),
                command: vec![program],
                cwd,
                parsed_cmd: Vec::new(),
                source: ExecCommandSource::UnifiedExecStartup,
                plugin_id: None,
                script_path: None,
                interaction_input: None,
                aggregated_output: String::from_utf8_lossy(&buffer).into_owned(),
                exit_code,
                duration: Duration::from_millis(
                    chrono::Utc::now()
                        .timestamp_millis()
                        .saturating_sub(started_ms)
                        .max(0) as u64,
                ),
                status: if exit_code == 0 {
                    ExecCommandStatus::Completed
                } else {
                    ExecCommandStatus::Failed
                },
            };
            session
                .send_event_raw(Event {
                    id: turn_id,
                    msg: EventMsg::ExecCommandEnd(end),
                })
                .await;
            process.exit_published.cancel();
        });
        Ok(entry)
    }
}
