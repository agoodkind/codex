//! [ag] Preserve the final unread poll of a command without starting a new process.
use super::MAX_UNIFIED_EXEC_PROCESSES;
use super::ProcessEntry;
use super::ProcessStore;
use super::TerminalSession;
use super::UnifiedExecContext;
use super::UnifiedExecError;
use super::UnifiedExecProcess;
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
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Weak;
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
}

impl std::fmt::Debug for CompletedCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompletedCommand")
            .field("process_id", &self.process_id)
            .field("exit_code", &self.exit_code)
            .finish_non_exhaustive()
    }
}

impl ProcessEntry {
    fn can_transfer(&self) -> bool {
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
        let buffer = self
            .process
            .output_handles()
            .output_buffer
            .try_lock()
            .ok()?;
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
            tool_cwd: (self.environment_id == codex_exec_server::LOCAL_ENVIRONMENT_ID)
                .then(|| self.cwd.clone()),
            failure: self.process.failure_message(),
        })
    }
}

/// A restored result can satisfy a final poll without launching a command.
#[derive(Clone, Debug)]
pub(super) enum TerminalProcess {
    Live(Arc<UnifiedExecProcess>),
    Completed(Arc<CompletedCommand>),
}

#[cfg(test)]
impl TerminalProcess {
    pub(super) fn live(&self) -> &Arc<UnifiedExecProcess> {
        let Self::Live(process) = self else {
            panic!("expected a live terminal")
        };
        process
    }
}

/// Results that a server update copies, and results that it restored.
#[derive(Default)]
pub(super) struct Transfer {
    completed: HashMap<i32, Arc<CompletedCommand>>,
    // The live terminals at the time of the copy. Any other set needs a new copy.
    captured: Option<HashMap<i32, Weak<UnifiedExecProcess>>>,
    transferred: bool,
}

impl Transfer {
    pub(super) fn contains(&self, id: i32) -> bool {
        self.completed.contains_key(&id)
    }

    pub(super) fn session(&self, process_id: i32) -> Option<TerminalSession> {
        let result = self.completed.get(&process_id)?;
        Some(TerminalSession {
            process_id,
            process: TerminalProcess::Completed(Arc::clone(result)),
            call_id: result.call_id.clone(),
            environment_id: result.environment_id.clone(),
        })
    }

    /// Require a new copy because a poll can change the output.
    pub(super) fn begin_poll(&mut self) -> Result<(), UnifiedExecError> {
        if self.transferred {
            return Err(UnifiedExecError::Cancelled);
        }
        self.captured = None;
        Ok(())
    }

    /// Drop one restored result when the store contains the maximum number of terminals.
    pub(super) fn prune(&mut self, live: usize) -> bool {
        if live + self.completed.len() < MAX_UNIFIED_EXEC_PROCESSES {
            return false;
        }
        let Some(id) = self.completed.keys().next().copied() else {
            return false;
        };
        self.remove(id);
        true
    }

    pub(super) fn clear(&mut self) {
        self.completed.clear();
        self.captured = None;
    }

    fn remove(&mut self, id: i32) {
        self.captured = None;
        self.completed.remove(&id);
    }
}

/// Locks the store after the update has checked that its copy is current.
pub(crate) struct ReservedCommands<'a>(MutexGuard<'a, ProcessStore>);

impl ReservedCommands<'_> {
    pub(crate) fn commit_transfer(&mut self) {
        self.0.fork.transferred = true;
    }
}

impl ProcessStore {
    fn live(&self) -> HashMap<i32, Weak<UnifiedExecProcess>> {
        self.processes
            .iter()
            .map(|(id, entry)| (*id, Arc::downgrade(&entry.process)))
            .collect()
    }

    fn copy_is_current(&self) -> bool {
        self.fork.captured.as_ref().is_some_and(|captured| {
            captured.len() == self.processes.len()
                && self.processes.iter().all(|(id, entry)| {
                    captured
                        .get(id)
                        .is_some_and(|process| process.as_ptr() == Arc::as_ptr(&entry.process))
                })
        })
    }

    fn id_in_use(&self, id: i32) -> bool {
        self.processes.contains_key(&id)
            || self.fork.contains(id)
            || self
                .launch_ids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&id)
    }

    fn empty(&self) -> bool {
        self.processes.is_empty() && self.fork.completed.is_empty()
    }
}

impl CodexThread {
    /// Copy only completed commands that have published their final events.
    /// A busy terminal or an outstanding approval requires the original owner.
    pub async fn completed_commands_for_update(&self) -> Option<Vec<CompletedCommand>> {
        self.session
            .services
            .unified_exec_manager
            .capture_completed()
            .await
    }

    /// Restore read-only terminal results before allowing another model request.
    pub async fn restore_completed_commands(
        &self,
        commands: Vec<CompletedCommand>,
    ) -> CodexResult<()> {
        self.session
            .services
            .unified_exec_manager
            .restore_completed(commands)
            .await
    }
}

impl UnifiedExecProcessManager {
    /// A running turn may still need output from a command that already exited.
    pub(crate) async fn has_uncollected_commands(&self) -> bool {
        !self.process_store.lock().await.empty()
    }

    pub(crate) async fn begin_command_transfer(&self) -> bool {
        let mut store = self.process_store.lock().await;
        store.fork.captured = store.empty().then(HashMap::new);
        !store.fork.transferred && store.processes.values().all(ProcessEntry::can_transfer)
    }

    // Core checks the same store again after the host has copied the results.
    // A poll, process start or deletion invalidates an earlier copy.
    pub(crate) fn reserve_completed_commands(&self) -> Option<ReservedCommands<'_>> {
        let store = self.process_store.try_lock().ok()?;
        if store.fork.transferred || !store.copy_is_current() {
            return None;
        }
        Some(ReservedCommands(store))
    }

    pub(super) async fn capture_completed(&self) -> Option<Vec<CompletedCommand>> {
        let mut store = self.process_store.lock().await;
        if store.fork.transferred
            || store.processes.len() + store.fork.completed.len() > MAX_UNIFIED_EXEC_PROCESSES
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
        for command in store.fork.completed.values() {
            record(command.as_ref().clone())?;
        }
        for entry in store.processes.values() {
            record(entry.snapshot()?)?;
        }
        store.fork.captured = Some(store.live());
        Some(captured)
    }

    pub(super) async fn restore_completed(
        &self,
        commands: Vec<CompletedCommand>,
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
        if store.fork.transferred
            || store.processes.len() + store.fork.completed.len() + commands.len()
                > MAX_UNIFIED_EXEC_PROCESSES
            || commands.iter().any(|command| {
                !(1_000..100_000).contains(&command.process_id)
                    || store.id_in_use(command.process_id)
                    || !ids.insert(command.process_id)
            })
        {
            return Err(CodexErr::InvalidRequest(
                "Invalid or duplicate terminal ID in update".into(),
            ));
        }
        store.fork.captured = None;
        for command in commands {
            store
                .fork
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
        if store.fork.transferred
            || context.cancellation_token.is_cancelled()
            || context.step_context.turn_cancellation.is_cancelled()
        {
            return Err(UnifiedExecError::Cancelled);
        }
        if !store
            .fork
            .completed
            .get(&process_id)
            .is_some_and(|current| Arc::ptr_eq(current, command))
        {
            return Err(UnifiedExecError::UnknownProcessId { process_id });
        }
        store.fork.remove(process_id);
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
