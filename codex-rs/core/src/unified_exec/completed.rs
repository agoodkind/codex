//! [ag] Retain completed output and reconnect running terminals across daemon updates.
use super::MAX_UNIFIED_EXEC_PROCESSES;
use super::ProcessEntry;
use super::ProcessStore;
use super::UnifiedExecContext;
use super::UnifiedExecError;
use super::UnifiedExecProcessManager;
use super::WriteStdinRequest;
use super::generate_chunk_id;
use super::output::CapturedStream;
use crate::CodexThread;
use crate::tools::context::ExecCommandToolOutput;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_utils_output_truncation::approx_tokens_from_byte_count;
use codex_utils_path_uri::PathUri;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::MutexGuard;

// The private socket frames each completed terminal separately.
const MAX_COMMAND_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct CompletedCommand {
    process_id: i32,
    pub(super) call_id: String,
    pub(super) environment_id: String,
    exit_code: Option<i32>,
    output: String,
    omitted_bytes: usize,
    original_tokens: usize,
    hook_command: String,
    tool_cwd: Option<PathUri>,
    failure: Option<String>,
    #[cfg(unix)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker: Option<WorkerSnapshot>,
}

impl std::fmt::Debug for CompletedCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletedCommand")
            .field("process_id", &self.process_id)
            .field("exit_code", &self.exit_code)
            .finish_non_exhaustive()
    }
}

#[cfg(unix)]
#[derive(Clone, Serialize, Deserialize)]
struct WorkerSnapshot {
    ticket: super::host::Ticket,
    permissions: super::TerminalPermissions,
    tty: bool,
    pending: String,
    transcript: String,
    // Freeze the output cursor until Core commits or abandons this snapshot.
    #[serde(skip)]
    _freeze: Option<Arc<tokio::sync::OwnedMutexGuard<super::host::Ticket>>>,
    #[serde(skip)]
    _lease: Option<Arc<std::fs::File>>,
}

impl CompletedCommand {
    pub fn is_live(&self) -> bool {
        #[cfg(unix)]
        {
            self.worker.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
}

impl ProcessEntry {
    fn can_transfer(&self) -> bool {
        #[cfg(unix)]
        if self.process.worker().is_some() && !self.process.has_exited() {
            return self.permissions.transferable()
                && self.network_approval.is_none()
                && !self.initial_exec_command_active.load(Ordering::Acquire);
        }
        self.process.has_exited()
            && self.process.exit_published.is_cancelled()
            && self.process.output_handles().output_closed.is_cancelled()
            && !self.initial_exec_command_active.load(Ordering::Acquire)
            && self.network_approval.is_none()
    }

    fn snapshot(&self) -> Option<CompletedCommand> {
        if !self.can_transfer() {
            return None;
        }
        let _interaction = self.process.interaction_lock().try_lock_owned().ok()?;
        #[cfg(unix)]
        let freeze = if let Some(client) = self.process.worker()
            && !self.process.has_exited()
        {
            if !client.ready.is_cancelled() {
                return None;
            }
            let guard = Arc::clone(&client.ticket).try_lock_owned().ok()?;
            if self.process.has_exited() {
                return None;
            }
            Some(guard)
        } else {
            None
        };
        let buffer = self
            .process
            .output_handles()
            .output_buffer
            .try_lock()
            .ok()?;
        #[cfg(unix)]
        let worker = if let Some(guard) = freeze {
            use base64::Engine;
            let encoder = base64::engine::general_purpose::STANDARD;
            let lease = guard
                .reserve()
                .inspect_err(|error| tracing::warn!(%error,"Cannot reserve terminal during update"))
                .ok()?;
            Some(WorkerSnapshot {
                ticket: guard.clone(),
                _lease: Some(Arc::new(lease)),
                permissions: self.permissions.clone(),
                tty: self.tty,
                pending: encoder.encode(buffer.pending.to_bytes_with_omission_marker()),
                transcript: encoder.encode(buffer.transcript.to_bytes_with_omission_marker()),
                _freeze: Some(Arc::new(guard)),
            })
        } else {
            None
        };
        let output = CapturedStream::from(&buffer.pending);
        Some(CompletedCommand {
            process_id: self.process_id,
            call_id: self.call_id.clone(),
            environment_id: self.environment_id.clone(),
            exit_code: self.process.exit_code(),
            output: output.text,
            omitted_bytes: output.omitted_bytes,
            original_tokens: usize::try_from(approx_tokens_from_byte_count(
                buffer.pending.total_bytes(),
            ))
            .unwrap_or(usize::MAX),
            hook_command: self.hook_command.clone(),
            tool_cwd: (self.environment_id == codex_exec_server::LOCAL_ENVIRONMENT_ID
                || !self.process.has_exited())
            .then(|| self.cwd.clone()),
            failure: self.process.failure_message(),
            #[cfg(unix)]
            worker,
        })
    }
}

impl ProcessStore {
    pub(crate) fn commit_transfer(&mut self) {
        self.transferred = true;
        #[cfg(unix)]
        for entry in self.processes.values() {
            if let Some(worker) = entry.process.worker() {
                worker.detached.cancel();
            }
        }
    }

    fn empty(&self) -> bool {
        self.processes.is_empty() && self.completed.is_empty()
    }
}

impl CodexThread {
    /// Capture terminal receipts only after each active interaction completes.
    pub async fn completed_commands_for_update(&self) -> Option<Vec<CompletedCommand>> {
        self.session
            .services
            .unified_exec_manager
            .capture_completed()
            .await
    }

    /// [ag] Report terminal IDs without command text, output, or host credentials.
    pub async fn pending_update_terminals(&self) -> Vec<i32> {
        let manager = &self.session.services.unified_exec_manager;
        let store = manager.process_store.lock().await;
        let mut ids = store
            .processes
            .values()
            .filter(|entry| !entry.can_transfer())
            .map(|entry| entry.process_id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    /// [ag] Only acknowledge new output after every worker and turn can resume.
    pub async fn activate_transferred_commands(&self) {
        #[cfg(unix)]
        for entry in self
            .session
            .services
            .unified_exec_manager
            .process_store
            .lock()
            .await
            .processes
            .values()
        {
            if let Some(worker) = entry.process.worker() {
                worker.activated.cancel();
            }
        }
    }

    /// Restore commands before allowing another model request.
    pub async fn restore_completed_commands(
        &self,
        commands: Vec<CompletedCommand>,
    ) -> CodexResult<()> {
        self.session
            .services
            .unified_exec_manager
            .restore_commands(commands, Some(&self.session))
            .await
    }
}

#[cfg(unix)]
#[path = "restore.rs"]
mod restore;

impl UnifiedExecProcessManager {
    pub(crate) async fn begin_command_transfer(&self) -> bool {
        let mut store = self.process_store.lock().await;
        store.captured = store.empty();
        !store.transferred && store.processes.values().all(ProcessEntry::can_transfer)
    }

    // Core checks the same store again after the host has copied the results.
    // A poll, process start or deletion invalidates an earlier copy.
    pub(crate) fn reserve_completed_commands(&self) -> Option<MutexGuard<'_, ProcessStore>> {
        let store = self.process_store.try_lock().ok()?;
        if store.transferred || !store.captured {
            return None;
        }
        Some(store)
    }

    pub(super) async fn capture_completed(&self) -> Option<Vec<CompletedCommand>> {
        let mut store = self.process_store.lock().await;
        if store.transferred
            || store.processes.len() + store.completed.len() > MAX_UNIFIED_EXEC_PROCESSES
        {
            return None;
        }
        let mut captured = Vec::new();
        let mut record = |command: CompletedCommand| {
            if serde_json::to_vec(&command).ok()?.len() > MAX_COMMAND_BYTES {
                return None;
            }
            captured.push(command);
            Some(())
        };
        for command in store.completed.values() {
            record(command.as_ref().clone())?;
        }
        for entry in store.processes.values() {
            record(entry.snapshot()?)?;
        }
        store.captured = true;
        Some(captured)
    }

    #[cfg(test)]
    pub(super) async fn restore_completed(
        &self,
        commands: Vec<CompletedCommand>,
    ) -> CodexResult<()> {
        self.restore_commands(commands, None).await
    }

    async fn restore_commands(
        &self,
        commands: Vec<CompletedCommand>,
        _session: Option<&Arc<crate::session::session::Session>>,
    ) -> CodexResult<()> {
        if commands.len() > MAX_UNIFIED_EXEC_PROCESSES
            || commands.iter().any(|command| {
                !serde_json::to_vec(command).is_ok_and(|bytes| bytes.len() <= MAX_COMMAND_BYTES)
            })
        {
            return Err(CodexErr::InvalidRequest(
                "Invalid terminal snapshot size".into(),
            ));
        }
        let mut store = self.process_store.lock().await;
        let mut ids = HashSet::new();
        if store.transferred
            || store.processes.len() + store.completed.len() + commands.len()
                > MAX_UNIFIED_EXEC_PROCESSES
            || commands.iter().any(|command| {
                !(1_000..100_000).contains(&command.process_id)
                    || store.reserved_process_ids.contains(&command.process_id)
                    || !ids.insert(command.process_id)
            })
        {
            return Err(CodexErr::InvalidRequest(
                "Invalid or duplicate terminal ID in update".into(),
            ));
        }
        #[cfg(unix)]
        let mut staged = Vec::new();
        #[cfg(unix)]
        let mut workers = Vec::new();
        #[cfg(unix)]
        for command in &commands {
            if let Some(worker) = &command.worker {
                let session = _session
                    .ok_or_else(|| CodexErr::InvalidRequest("Missing terminal session".into()))?;
                let entry = worker
                    .restore(command, session)
                    .await
                    .map_err(|err| CodexErr::Fatal(format!("Cannot restore terminal: {err}")))?;
                if let Some(client) = entry.process.worker() {
                    staged.push(client.detached.clone().drop_guard());
                }
                workers.push(entry);
            }
        }
        store.captured = false;
        store.reserved_process_ids.extend(ids);
        // A failed attachment leaves the previous receipt available for rollback.
        #[cfg(unix)]
        for guard in staged {
            guard.disarm();
        }
        #[cfg(unix)]
        for entry in workers {
            store.processes.insert(entry.process_id, entry);
        }
        for command in commands {
            if command.is_live() {
                continue;
            }
            store
                .completed
                .insert(command.process_id, Arc::new(command));
        }
        Ok(())
    }

    pub(super) async fn collect_completed(
        &self,
        context: &UnifiedExecContext,
        request: WriteStdinRequest<'_>,
        command: &Arc<CompletedCommand>,
    ) -> Result<ExecCommandToolOutput, UnifiedExecError> {
        if !request.input.is_empty() {
            return Err(UnifiedExecError::StdinClosed);
        }
        let process_id = command.process_id;
        let mut store = self.process_store.lock().await;
        if store.transferred
            || context.cancellation_token.is_cancelled()
            || context.step_context.turn_cancellation.is_cancelled()
        {
            return Err(UnifiedExecError::Cancelled);
        }
        if !store
            .completed
            .get(&process_id)
            .is_some_and(|current| Arc::ptr_eq(current, command))
        {
            return Err(UnifiedExecError::UnknownProcessId { process_id });
        }
        store.remove(process_id);
        drop(store);
        context
            .session
            .services
            .rollout_thread_trace
            .record_stdin_target(
                &context.step_context.turn.sub_id,
                &context.call_id,
                &command.call_id,
            );
        if let Some(message) = &command.failure {
            return Err(UnifiedExecError::process_failed(message.clone()));
        }
        Ok(ExecCommandToolOutput {
            event_call_id: command.call_id.clone(),
            chunk_id: generate_chunk_id(),
            wall_time: Duration::ZERO,
            raw_output: CapturedStream {
                text: command.output.clone(),
                omitted_bytes: command.omitted_bytes,
            },
            original_token_count: Some(command.original_tokens),
            truncation_policy: request.truncation_policy,
            max_output_tokens: request.max_output_tokens,
            process_id: None,
            exit_code: command.exit_code,
            hook_command: Some(command.hook_command.clone()),
            tool_cwd: command.tool_cwd.clone(),
        })
    }
}
