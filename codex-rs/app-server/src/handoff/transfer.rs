//! [ag] Only one daemon can write a chat. Close the source before loading the
//! destination and wait for client subscriptions before resuming an unfinished turn.

mod tree;
use crate::message_processor::MessageProcessor;
use crate::request_processors::ThreadResumeTarget;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_protocol::SandboxMode;
use codex_app_server_protocol::ThreadEnvironment;
use codex_app_server_protocol::ThreadResumeParams;
use codex_app_server_transport::ConnectionId;
use codex_config::SandboxModeRequirement;
use codex_config::sandbox_mode_requirement_for_permission_profile;
use codex_core::CodexThread;
use codex_core::IdleUpdateBlocker;
use codex_core::IdleUpdateOutcome;
use codex_core::NotSubmittedReason;
use codex_core::RecoverTurnRequest;
use codex_core::StartIfIdleSubmission;
use codex_core::SuspendTurnOutcome;
use codex_core::ThreadEvictionOutcome;
use codex_core::TurnInputRequest;
use codex_core::TurnInputSubmission;
use codex_protocol::ThreadId;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use codex_protocol::mcp::ClientMcpExtensions;
use codex_protocol::models::ActivePermissionProfile;
use codex_protocol::models::PermissionProfile;
use codex_protocol::protocol::EnvironmentConfigState;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::ThreadSettingsOverrides;
use codex_protocol::protocol::ThreadSettingsSnapshot;
use codex_protocol::turn_input::CyberAccessProgram;
use codex_protocol::turn_input::PromptCacheTtl;
use codex_rollout::RolloutItem;
use codex_thread_store::PersistContext;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
pub(super) use tree::load;
pub(super) use tree::resume;
pub(super) use tree::roots;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Transfer {
    pub(super) id: ThreadId,
    pub(super) turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) children: Vec<Transfer>,
    #[serde(skip)]
    pub(super) clients: Vec<ConnectionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snapshot_id: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response_id: Option<uuid::Uuid>,
    #[serde(skip)]
    response: Option<Vec<u8>>,
    #[serde(default)]
    compaction: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    command_ids: Vec<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history_ids: Vec<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question_id: Option<uuid::Uuid>,
    #[serde(skip)]
    question: Option<codex_core::PendingQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    voice_id: Option<uuid::Uuid>,
    #[serde(skip)]
    voice: Option<Vec<u8>>,
    #[serde(skip)]
    temporary: Option<Arc<tree::TemporaryChat>>,
    #[serde(skip)]
    snapshot: Option<EnvironmentSnapshot>,
    #[serde(skip)]
    commands: Vec<codex_core::CompletedCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wake_root_after: Option<String>,
    settings: ThreadSettingsSnapshot,
    environment: ThreadEnvironment,
    extensions: HashMap<String, serde_json::Value>,
    cache_ttl: Option<CacheTtl>,
    program: Option<CyberAccessProgram>,
    // The original daemon pins the launch environment only from the safe
    // boundary until recovery. The transfer message never includes exports.
    #[serde(skip)]
    _launch: Option<Arc<dyn Send + Sync>>,
}

// The model API only serializes PromptCacheTtl. Keep the wire choices explicit.
#[derive(Clone, Copy, Serialize, Deserialize)]
enum CacheTtl {
    ThirtyMinutes,
    TwelveHours,
}

async fn local_environment(thread: &CodexThread) -> Option<ThreadEnvironment> {
    if thread.session_source().is_non_root_agent() {
        return None;
    }
    member_environment(thread).await
}

async fn member_environment(thread: &CodexThread) -> Option<ThreadEnvironment> {
    let config = thread.config_snapshot().await;
    let [environment] = config.environment_selections() else {
        return None;
    };
    if environment.config != EnvironmentConfigState::FromThread {
        return None;
    }
    Some(environment.into())
}

// [ag] A remote terminal can resume only with the original executor and routing policy.
pub(super) fn remote_identity(processor: &MessageProcessor) -> Option<String> {
    use sha2::{Digest, Sha256};
    let manager = processor
        .thread_processor
        .thread_manager
        .environment_manager();
    let id = manager.default_environment_id()?;
    let connection = manager.get_environment(id)?.terminal_connection()?;
    let payload = serde_json::to_vec(&(id, connection)).ok()?;
    Some(format!("remote/v1/{:x}", Sha256::digest(payload)))
}

async fn requests_resolved(processor: &MessageProcessor, id: ThreadId) -> bool {
    let threads = &processor.thread_processor;
    if !threads
        .outgoing
        .pending_requests_for_thread(id)
        .await
        .is_empty()
    {
        return false;
    }
    without_interrupts(processor, id).await
}

async fn without_interrupts(processor: &MessageProcessor, id: ThreadId) -> bool {
    let threads = &processor.thread_processor;
    let state = threads.thread_state_manager.thread_state(id).await;
    let state = state.lock().await;
    state.pending_interrupts.is_empty() && state.network_approvals.is_empty()
}

// A child can still receive work from an active parent. Leave it available
// until every session in the tree finishes its current turn.
async fn tree_idle(processor: &MessageProcessor, thread: &CodexThread) -> bool {
    let manager = &processor.thread_processor.thread_manager;
    for id in manager.list_thread_ids().await {
        if let Ok(other) = manager.get_thread(id).await
            && other.agent_tree_id() == thread.agent_tree_id()
            && other.has_active_turn().await
        {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blocker {
    ClientRequest,
    Unloading,
    AttachedEphemeral,
    ActiveTree,
    ChildSettings,
    ActiveTurn,
    Core(IdleUpdateBlocker),
}

pub(super) enum Release {
    Deferred(Blocker),
    Gone,
    Ready(Box<Transfer>),
}

async fn notify_release(
    processor: &MessageProcessor,
    id: ThreadId,
    clients: &mut Vec<codex_app_server_transport::ConnectionId>,
) {
    *clients = processor
        .thread_processor
        .thread_state_manager
        .subscribed_connection_ids(id)
        .await;
    super::Router::notice(processor, clients, id, super::version(), true, true).await;
}

pub(super) async fn release(
    processor: &MessageProcessor,
    id: ThreadId,
    cancel: &CancellationToken,
    router: &super::Router,
    clients: &mut Vec<codex_app_server_transport::ConnectionId>,
) -> Result<Release> {
    let threads = &processor.thread_processor;
    if cancel.is_cancelled()
        || threads
            .pending_thread_unloads
            .lock()
            .await
            .contains_key(&id)
    {
        return Ok(Release::Deferred(Blocker::Unloading));
    }
    let Ok(thread) = threads.thread_manager.get_thread(id).await else {
        return Ok(Release::Gone);
    };
    if thread.has_shutdown_status() {
        thread.wait_until_terminated().await;
        if !router.reserve(&processor.turn_admission, id).await {
            return Ok(Release::Deferred(Blocker::ClientRequest));
        }
        notify_release(processor, id, clients).await;
        retire(processor, id, &thread).await?;
        return Ok(Release::Gone);
    }
    let ephemeral = thread.config_snapshot().await.ephemeral;
    let environment = local_environment(&thread)
        .await
        .filter(|_| !ephemeral || router.live);
    let environment = match environment {
        Some(environment)
            if environment.environment_id != codex_exec_server::LOCAL_ENVIRONMENT_ID =>
        {
            let manager = threads.thread_manager.environment_manager();
            if router.live
                && manager.default_environment_id() == Some(environment.environment_id.as_str())
                && let Some(expected) = remote_identity(processor)
                && super::bridge::command(&router.path, "transfer:remote".into()).await? == expected
            {
                Some(environment)
            } else {
                None
            }
        }
        local => local,
    };
    let Some(environment) = environment else {
        if thread.config_snapshot().await.ephemeral
            && threads.thread_state_manager.has_subscribers(id).await
        {
            return Ok(Release::Deferred(Blocker::AttachedEphemeral));
        }
        if !tree_idle(processor, &thread).await {
            return Ok(Release::Deferred(Blocker::ActiveTree));
        }
        if cancel.is_cancelled()
            || !requests_resolved(processor, id).await
            || !router.reserve(&processor.turn_admission, id).await
        {
            return Ok(Release::Deferred(Blocker::ClientRequest));
        }
        if let Some(outcome) = threads
            .thread_manager
            .try_evict_v2_thread_for_update(Arc::clone(&thread))
            .await?
        {
            if outcome != ThreadEvictionOutcome::Evicted {
                return Ok(Release::Deferred(Blocker::ActiveTree));
            }
            // [ag] Eviction already removed this child. A parent can reload
            // the same ID while the previous listener finishes.
            let _resume = threads.thread_state_manager.lock_goal_resume(id).await;
            if threads.thread_manager.get_thread(id).await.is_err() {
                threads.finalize_thread_teardown(id).await;
            }
            return Ok(Release::Gone);
        }
        if !thread.shutdown_if_idle_for_update().await? {
            return Ok(Release::Deferred(Blocker::ActiveTree));
        }
        notify_release(processor, id, clients).await;
        retire(processor, id, &thread).await?;
        return Ok(Release::Gone);
    };
    if !ephemeral {
        threads
            .thread_store
            .persist_thread(id, PersistContext::Standard)
            .await?;
    }
    if router.live {
        return tree::release(processor, &thread, router, clients, cancel).await;
    }
    let mut launch: Option<Arc<dyn Send + Sync>> = None;
    let mut wake_root_after = None;
    let (turn_id, cache_ttl, program) = if thread.has_active_turn().await {
        let Some((turn_id, options, _)) = thread.interrupted_turn().await else {
            return Ok(Release::Deferred(Blocker::ActiveTurn));
        };
        match thread
            .suspend_for_update_if(&turn_id, cancel, async || {
                launch = Some(Arc::new(
                    codex_app_server_transport::pin_launch_environment().await,
                ));
                requests_resolved(processor, id).await
                    && local_environment(&thread).await.as_ref() == Some(&environment)
                    && router.reserve(&processor.turn_admission, id).await
            })
            .await?
        {
            SuspendTurnOutcome::Suspended { turn_id } => {
                let ttl = options.prompt_cache_ttl.map(|ttl| match ttl {
                    PromptCacheTtl::ThirtyMinutes => CacheTtl::ThirtyMinutes,
                    PromptCacheTtl::TwelveHours => CacheTtl::TwelveHours,
                });
                (Some(turn_id), ttl, options.cyber_access_program)
            }
            SuspendTurnOutcome::NotActive | SuspendTurnOutcome::UnsupportedTask => {
                return Ok(Release::Deferred(Blocker::ActiveTurn));
            }
        }
    } else {
        if cancel.is_cancelled()
            || !requests_resolved(processor, id).await
            || !router.reserve(&processor.turn_admission, id).await
        {
            return Ok(Release::Deferred(Blocker::ClientRequest));
        }
        match thread.release_idle_for_update().await? {
            IdleUpdateOutcome::Deferred(reason) => {
                return Ok(Release::Deferred(Blocker::Core(reason)));
            }
            IdleUpdateOutcome::Released {
                wake_root_after: wake,
            } => wake_root_after = wake,
        }
        (None, None, None)
    };
    notify_release(processor, id, clients).await;
    let transfer = Transfer {
        id,
        turn_id,
        children: Vec::new(),
        clients: clients.clone(),
        snapshot_id: None,
        command_ids: Vec::new(),
        history_ids: Vec::new(),
        question_id: None,
        question: None,
        temporary: None,
        snapshot: None,
        commands: Vec::new(),
        wake_root_after,
        settings: thread.thread_settings_snapshot().await,
        environment,
        extensions: thread
            .client_mcp_extensions()
            .iter()
            .map(|(key, value)| (key.to_owned(), value.clone()))
            .collect(),
        cache_ttl,
        program,
        _launch: launch,
        response_id: None,
        response: None,
        compaction: false,
        voice_id: None,
        voice: None,
    };
    retire(processor, id, &thread).await?;
    Ok(Release::Ready(Box::new(transfer)))
}

async fn retire(
    processor: &MessageProcessor,
    id: ThreadId,
    thread: &Arc<CodexThread>,
) -> Result<()> {
    let threads = &processor.thread_processor;
    let _resume = threads.thread_state_manager.lock_goal_resume(id).await;
    let current = threads.thread_manager.get_thread(id).await?;
    ensure!(
        Arc::ptr_eq(&current, thread),
        "Chat {id} changed during the update"
    );
    if !thread.session_source().is_non_root_agent() {
        threads
            .thread_manager
            .request_agent_tree_shutdown(id)
            .await?
            .wait()
            .await?;
    }
    let state = threads.thread_state_manager.thread_state(id).await;
    let drain = {
        let state = state.lock().await;
        if state.listener_matches(thread) {
            state.shutdown_drain.clone()
        } else {
            None
        }
    };
    if let Some(mut drain) = drain {
        drain
            .wait_for(|complete| *complete)
            .await
            .context("The chat listener stopped before shutdown")?;
    }
    threads
        .thread_manager
        .remove_thread_if_matches(&id, thread)
        .await
        .context("The original chat runtime changed during shutdown")?;
    threads.finalize_thread_teardown(id).await;
    Ok(())
}

pub(super) async fn discard(processor: &MessageProcessor, id: ThreadId) -> Result<()> {
    let Ok(thread) = processor
        .thread_processor
        .thread_manager
        .get_thread(id)
        .await
    else {
        return Ok(());
    };
    let manager = &processor.thread_processor.thread_manager;
    let mut children = Vec::new();
    for member in manager.list_thread_ids().await {
        if let Ok(child) = manager.get_thread(member).await
            && child.agent_tree_id() == thread.agent_tree_id()
        {
            ensure!(
                !child.has_active_turn().await,
                "Chat {member} already started work"
            );
            if member != id {
                children.push((member, child));
            }
        }
    }
    if children.is_empty() {
        ensure!(
            thread.shutdown_if_idle_for_update().await?,
            "Chat {id} already started work"
        );
    } else {
        manager
            .request_agent_tree_shutdown(id)
            .await?
            .wait()
            .await?;
        for (member, child) in children {
            if manager.get_thread(member).await.is_ok() {
                retire(processor, member, &child).await?;
            }
        }
    }
    retire(processor, id, &thread).await
}

// Resolve a named profile against the successor's current policy. A legacy
// sandbox selection belongs to the conversation even when the defaults differ.
fn resume_permissions(
    active: Option<&ActivePermissionProfile>,
    permissions: &PermissionProfile,
) -> (Option<String>, Option<SandboxMode>) {
    if let Some(profile) = active {
        return (Some(profile.id.clone()), None);
    }
    let sandbox = match sandbox_mode_requirement_for_permission_profile(permissions) {
        SandboxModeRequirement::WorkspaceWrite => Some(SandboxMode::WorkspaceWrite),
        SandboxModeRequirement::ReadOnly => Some(SandboxMode::ReadOnly),
        SandboxModeRequirement::DangerFullAccess => Some(SandboxMode::DangerFullAccess),
        SandboxModeRequirement::ExternalSandbox => None,
    };
    (None, sandbox)
}

async fn load_root(processor: &MessageProcessor, transfer: &Transfer) -> Result<()> {
    let threads = &processor.thread_processor;
    let id = transfer.id;
    ensure!(
        threads.thread_manager.get_thread(id).await.is_err(),
        "Chat {id} already has a writer"
    );
    let settings = &transfer.settings;
    let (permissions, sandbox) = resume_permissions(
        settings.active_permission_profile.as_ref(),
        &settings.permission_profile,
    );
    let result = async {
        threads
            .thread_resume(
                ThreadResumeTarget::Update(
                    transfer
                        .temporary
                        .as_ref()
                        .map(|chat| Arc::clone(&chat.history)),
                    settings.reasoning_effort.clone(),
                ),
                ThreadResumeParams {
                    thread_id: id.to_string(),
                    model: Some(settings.model.clone()),
                    developer_instructions: transfer
                        .temporary
                        .as_ref()
                        .and_then(|chat| chat.developer_instructions.clone()),
                    model_provider: Some(settings.model_provider_id.clone()),
                    service_tier: Some(settings.service_tier.clone()),
                    cwd: Some(settings.cwd.to_string_lossy().into_owned()),
                    runtime_workspace_roots: settings
                        .runtime_workspace_roots
                        .clone()
                        .map(|roots| roots.into_iter().map(Into::into).collect()),
                    approval_policy: Some(settings.approval_policy.into()),
                    approvals_reviewer: Some(
                        settings
                            .requested_approvals_reviewer
                            .unwrap_or(settings.approvals_reviewer)
                            .into(),
                    ),
                    permissions,
                    sandbox,
                    exclude_turns: true,
                    ..Default::default()
                },
                None,
                None,
                ClientMcpExtensions::new(transfer.extensions.clone()),
            )
            .await
            .map_err(|error| anyhow::anyhow!("Cannot load chat {id}: {}", error.message))?;
        let thread = threads.thread_manager.get_thread(id).await?;
        validate(&thread, transfer).await
    }
    .await;
    if result.is_err() {
        discard(processor, id).await?;
    }
    result
}

async fn validate(thread: &CodexThread, transfer: &Transfer) -> Result<()> {
    ensure!(
        member_environment(thread).await.as_ref() == Some(&transfer.environment)
            && thread.config_snapshot().await.ephemeral == transfer.temporary.is_some(),
        "The workspace changed during the update"
    );
    let settings = thread.thread_settings_snapshot().await;
    ensure!(
        settings.permission_profile == transfer.settings.permission_profile
            && settings.approval_policy == transfer.settings.approval_policy
            && settings.approvals_reviewer == transfer.settings.approvals_reviewer
            && settings.model_provider_id == transfer.settings.model_provider_id
            && settings.model == transfer.settings.model,
        "The model or permissions changed during the update"
    );
    Ok(())
}

async fn verify_turn(thread: &CodexThread, turn_id: &str) -> Result<()> {
    let path = thread
        .rollout_path()
        .context("The chat does not have a saved history")?;
    let (history, _, errors) = codex_rollout::RolloutRecorder::load_rollout_items(&path).await?;
    ensure!(
        errors == 0 && unfinished(&history, turn_id),
        "Cannot verify unfinished turn {turn_id}"
    );
    Ok(())
}

async fn resume_member(
    processor: &MessageProcessor,
    transfer: &Transfer,
    barrier: &codex_core::UpdateBarrier,
) -> Result<()> {
    if transfer.turn_id.is_none() && transfer.wake_root_after.is_none() {
        return Ok(());
    }
    let thread = processor
        .thread_processor
        .thread_manager
        .get_thread(transfer.id)
        .await?;
    validate(&thread, transfer).await?;
    let Some(turn_id) = &transfer.turn_id else {
        if let Some(previous) = &transfer.wake_root_after {
            // [ag] Only the predecessor recorded by Core can wake the idle root.
            let result = thread
                .continue_turn_if_idle(TurnInputRequest::user_input(Vec::new()), previous.clone())
                .await?;
            ensure!(
                matches!(
                    result,
                    TurnInputSubmission::Started { .. }
                        | TurnInputSubmission::NotSubmitted {
                            reason: NotSubmittedReason::Superseded
                                | NotSubmittedReason::NotIdle
                                | NotSubmittedReason::PendingTriggerTurn
                                | NotSubmittedReason::PlanMode
                        }
                ),
                "Cannot wake chat {} after handoff: {result:?}",
                transfer.id
            );
        }
        return Ok(());
    };
    let settings = &transfer.settings;
    let request = RecoverTurnRequest {
        turn_id: turn_id.clone(),
        thread_settings: ThreadSettingsOverrides {
            collaboration_mode: Some(settings.collaboration_mode.clone()),
            disabled_plugin_ids: Some(settings.disabled_plugin_ids.clone()),
            service_tier: Some(settings.service_tier.clone()),
            summary: settings.reasoning_summary,
            personality: settings.personality,
            ..Default::default()
        },
        trace: None,
        prompt_cache_ttl: transfer.cache_ttl.map(|ttl| match ttl {
            CacheTtl::ThirtyMinutes => PromptCacheTtl::ThirtyMinutes,
            CacheTtl::TwelveHours => PromptCacheTtl::TwelveHours,
        }),
        cyber_access_program: transfer.program,
    };
    let started = match &transfer.snapshot {
        Some(environment) => {
            thread
                .recover_turn_for_update(request, environment.clone(), barrier)
                .await?
        }
        None => thread.recover_turn_if_idle(request).await?,
    };
    ensure!(
        matches!(started, StartIfIdleSubmission::Started { turn_id: ref actual, .. } if actual == turn_id),
        "Core did not accept recovery of turn {turn_id}"
    );
    Ok(())
}

fn unfinished(history: &[RolloutItem], turn_id: &str) -> bool {
    for item in history.iter().rev() {
        match item.event_msg() {
            Some(EventMsg::TurnStarted(event)) => return event.turn_id == turn_id,
            Some(EventMsg::TurnComplete(event)) if event.turn_id == turn_id => return false,
            Some(EventMsg::TurnAborted(event))
                if event.turn_id.as_deref().is_none_or(|id| id == turn_id) =>
            {
                return false;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_protocol::protocol::TurnAbortReason;
    use codex_protocol::protocol::TurnAbortedEvent;
    use codex_protocol::protocol::TurnStartedEvent;

    #[test]
    fn ag_handoff_restores_workspace_write_and_named_permissions() {
        let workspace = PermissionProfile::workspace_write();
        assert_eq!(
            resume_permissions(None, &workspace),
            (None, Some(SandboxMode::WorkspaceWrite))
        );
        let profile = ActivePermissionProfile::new("project");
        assert_eq!(
            resume_permissions(Some(&profile), &workspace),
            (Some("project".to_owned()), None)
        );
    }

    #[test]
    fn ag_update_recovers_only_the_latest_unfinished_turn() {
        let started = |id: &str| {
            RolloutItem::EventMsg(EventMsg::TurnStarted(TurnStartedEvent {
                turn_id: id.into(),
                turn_attribution: None,
                client_turn_id: None,
                root_turn_id: None,
                trace_id: None,
                started_at: None,
                model_context_window: None,
                collaboration_mode_kind: Default::default(),
            }))
        };
        let mut history = vec![started("original")];
        assert!(unfinished(&history, "original"));
        history.push(started("next"));
        assert!(!unfinished(&history, "original"));
        history.push(RolloutItem::EventMsg(EventMsg::TurnAborted(
            TurnAbortedEvent {
                turn_id: Some("next".into()),
                root_turn_id: None,
                client_turn_id: None,
                reason: TurnAbortReason::Interrupted,
                error: None,
                started_at: None,
                completed_at: None,
                duration_ms: None,
            },
        )));
        assert!(!unfinished(&history, "next"));
    }
}
