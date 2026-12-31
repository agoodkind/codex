//! [ag] Restore pending chat approvals and blocking questions across daemon updates.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::ServerRequest;
pub(crate) use codex_chat_tools::approvals::PendingChatToolApproval;
pub(crate) use codex_chat_tools::approvals::RestoredApprovalDecision;
pub(crate) use codex_chat_tools::approvals::approval_from_elicitation;
pub(crate) use codex_chat_tools::approvals::extract_call_id;
pub(crate) use codex_chat_tools::approvals::parse_restored_approval_decision;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;

use super::DELEGATION_TOOLS;
use super::DaemonThreadsRuntime;

const PENDING_APPROVALS_FILE: &str = "daemon-pending-chat-approvals.json";

#[derive(Debug, Deserialize, Serialize)]
struct SavedPendingApprovals {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writer: Option<String>,
    approvals: Vec<PendingChatToolApproval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    questions: Vec<(ThreadId, codex_core::UpdateQuestion)>,
}

#[derive(Clone, Debug)]
pub(super) struct ActivePendingApproval {
    pub(super) approval: PendingChatToolApproval,
}

fn file_path(codex_home: &Path) -> PathBuf {
    codex_home.join(PENDING_APPROVALS_FILE)
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "pending approvals path has no parent",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        PENDING_APPROVALS_FILE,
        uuid::Uuid::new_v4()
    ));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, bytes)?;
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

// A reconnect can request recovery again while the original prompt awaits a reply.
#[derive(Debug, PartialEq)]
pub(crate) enum ApprovalRecovery {
    Continue,
    Restore(Vec<PendingChatToolApproval>),
    Question(codex_core::UpdateQuestion),
    Claimed,
}

impl DaemonThreadsRuntime {
    pub(crate) fn note_pending_approval(
        &self,
        request_id: RequestId,
        approval: PendingChatToolApproval,
    ) {
        self.active_pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request_id, ActivePendingApproval { approval });
    }

    pub(crate) fn clear_pending_approval(&self, request_id: &RequestId) {
        self.active_pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(request_id);
    }

    pub(crate) async fn save_pending_approvals(
        &self,
        codex_home: &Path,
        writer: Option<String>,
    ) -> io::Result<()> {
        let Some(handles) = self.handles() else {
            return Ok(());
        };
        let active: Vec<(RequestId, PendingChatToolApproval)> = self
            .active_pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(id, entry)| (id.clone(), entry.approval.clone()))
            .collect();
        let mut pending_by_thread: HashMap<ThreadId, Vec<RequestId>> = HashMap::new();
        let mut to_save = Vec::new();
        for (request_id, approval) in active {
            if self.is_call_started(approval.thread_id, &approval.call_id) {
                continue;
            }
            let Ok(thread) = handles.thread_manager.get_thread(approval.thread_id).await else {
                continue;
            };
            let snapshot = thread.config_snapshot().await;
            if snapshot.ephemeral
                || snapshot.parent_thread_id.is_some()
                || snapshot.session_source.is_non_root_agent()
            {
                continue;
            }
            let live_ids = match pending_by_thread.entry(approval.thread_id) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let ids = handles
                        .outgoing
                        .pending_requests_for_thread(approval.thread_id)
                        .await
                        .into_iter()
                        .filter_map(|req| match req {
                            ServerRequest::McpServerElicitationRequest { request_id, .. } => {
                                Some(request_id)
                            }
                            _ => None,
                        })
                        .collect();
                    entry.insert(ids)
                }
            };
            if live_ids.contains(&request_id) {
                to_save.push(approval);
            }
        }
        // Capture the live wait, never a partial answer from the terminal.
        let mut questions = Vec::new();
        for id in handles.thread_manager.list_thread_ids().await {
            let Ok(thread) = handles.thread_manager.get_thread(id).await else {
                continue;
            };
            let Some(question) = thread.pending_update_question().await else {
                continue;
            };
            let expected = crate::handoff::question_id(id, question.id);
            if handles
                .outgoing
                .pending_requests_for_thread(id)
                .await
                .iter()
                .any(|request| {
                    matches!(request, ServerRequest::ToolRequestUserInput { request_id, params }
                    if request_id == &expected && params.turn_id == question.turn_id
                        && params.item_id == question.call_id)
                })
                && !thread.config_snapshot().await.ephemeral
            {
                questions.push((id, question));
            }
        }
        let path = file_path(codex_home);
        if to_save.is_empty() && questions.is_empty() {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            return Ok(());
        }
        let payload = serde_json::to_vec(&SavedPendingApprovals {
            writer,
            approvals: to_save,
            questions,
        })
        .map_err(io::Error::other)?;
        write_private_atomic(&path, &payload)
    }

    pub(crate) fn load_and_consume_pending_approvals(
        &self,
        codex_home: &Path,
        expected_writer: Option<&str>,
    ) -> Vec<String> {
        let path = file_path(codex_home);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => {
                let _ = std::fs::remove_file(&path);
                bytes
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(err) => {
                tracing::warn!(%err, "failed to read saved pending chat-tool approvals");
                let _ = std::fs::remove_file(&path);
                return Vec::new();
            }
        };
        let saved: SavedPendingApprovals = match serde_json::from_slice(&bytes) {
            Ok(saved) => saved,
            Err(err) => {
                tracing::warn!(%err, "ignoring malformed saved pending chat-tool approvals");
                return Vec::new();
            }
        };
        if let Some(expected) = expected_writer
            && saved.writer.as_deref() != Some(expected)
        {
            tracing::warn!("ignoring pending chat-tool approvals from an unmatched daemon writer");
            return Vec::new();
        }
        let mut restored = self
            .restored_pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut thread_ids = Vec::new();
        for approval in saved.approvals {
            if !DELEGATION_TOOLS.contains(&approval.tool_name.as_str()) {
                continue;
            }
            let Some(turn_id) = approval.turn_id.clone() else {
                tracing::warn!("Skipping a saved chat approval without a turn ID");
                continue;
            };
            let id_str = approval.thread_id.to_string();
            if !thread_ids.contains(&id_str) {
                thread_ids.push(id_str);
            }
            let state = restored
                .entry((approval.thread_id, turn_id))
                .or_insert_with(|| ApprovalRecovery::Restore(Vec::new()));
            if let ApprovalRecovery::Restore(requests) = state {
                requests.push(approval);
            }
        }
        for (thread, question) in saved.questions {
            let key = (thread, question.turn_id.clone());
            if let std::collections::hash_map::Entry::Vacant(entry) = restored.entry(key) {
                entry.insert(ApprovalRecovery::Question(question));
                thread_ids.push(thread.to_string());
            }
        }
        thread_ids
    }

    // Only the approval handler may continue this turn, including while it executes the tool.
    // Keep the claim for as long as the daemon can accept hints about its predecessor.
    pub(crate) fn claim_approval_recovery(
        &self,
        thread_id: ThreadId,
        turn_id: &str,
    ) -> ApprovalRecovery {
        let mut restored = self
            .restored_pending_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match restored.get_mut(&(thread_id, turn_id.to_owned())) {
            Some(state) => std::mem::replace(state, ApprovalRecovery::Claimed),
            None => ApprovalRecovery::Continue,
        }
    }
}
