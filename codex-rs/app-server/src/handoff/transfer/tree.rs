//! [ag] Transfer one writer and one continuation per member of a local agent tree.

use super::*;
use codex_core::LoadedSuspendedAgent;
use codex_protocol::protocol::MultiAgentVersion;
use std::collections::HashSet;

// [ag] Only opaque handles enter the control protocol. The client retains
// its transcript and the successor restores model context exclusively in memory.
#[derive(Serialize, Deserialize)]
pub(super) struct TemporaryChat {
    id: ThreadId,
    pub(super) history: Arc<Vec<RolloutItem>>,
    pub(super) developer_instructions: Option<String>,
}

const HISTORY_CHUNK: usize = 8 * 1024 * 1024;

fn transferable_child(thread: &CodexThread) -> bool {
    match thread.multi_agent_version() {
        Some(MultiAgentVersion::V1) => thread.session_source().parent_thread_id().is_some(),
        Some(version) if version.uses_v2_runtime() => {
            thread.session_source().get_agent_path().is_some()
        }
        _ => false,
    }
}

// [ag] A restored child inherits its parent's authority. Decline the pause
// before closing either writer if the source no longer matches that authority.
fn can_inherit(child: &Transfer, parent: &Transfer, legacy: bool) -> bool {
    let settings = &child.settings;
    let owner = &parent.settings;
    let extensions_match = if legacy {
        child.extensions.is_empty() && settings.model_provider_id == owner.model_provider_id
    } else {
        child.extensions == parent.extensions
    };
    extensions_match
        && child.environment == parent.environment
        && settings.cwd == owner.cwd
        && settings.permission_profile == owner.permission_profile
        && settings.approval_policy == owner.approval_policy
        && settings.approvals_reviewer == owner.approvals_reviewer
}

// A root coordinates its children. An unrelated chat can transfer independently.
pub(in crate::handoff) async fn roots(
    processor: &MessageProcessor,
    ids: &[ThreadId],
) -> HashSet<ThreadId> {
    let manager = &processor.thread_processor.thread_manager;
    let mut roots = HashSet::new();
    let mut children = Vec::new();
    for &id in ids {
        if let Ok(thread) = manager.get_thread(id).await {
            if transferable_child(&thread) && !thread.has_shutdown_status() {
                children.push((id, thread.agent_tree_id()));
            } else if local_environment(&thread).await.is_some() {
                roots.insert(thread.agent_tree_id());
            }
        }
    }
    let mut independent: HashSet<_> = ids.iter().copied().collect();
    for (id, tree) in children {
        if roots.contains(&tree) {
            independent.remove(&id);
        }
    }
    independent
}

impl Transfer {
    pub(in crate::handoff) fn members(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(self.children.iter())
    }

    async fn capture(thread: &CodexThread) -> Option<Self> {
        let id = thread.startup_metadata().thread_id;
        let environment = member_environment(thread).await?;
        let (turn_id, cache_ttl, program, snapshot) = if thread.has_active_turn().await {
            let (turn_id, options, _) = thread.interrupted_turn().await?;
            let snapshot = thread.active_turn_launch_environment(&turn_id).await?;
            let ttl = options.prompt_cache_ttl.map(|ttl| match ttl {
                PromptCacheTtl::ThirtyMinutes => CacheTtl::ThirtyMinutes,
                PromptCacheTtl::TwelveHours => CacheTtl::TwelveHours,
            });
            (
                Some(turn_id),
                ttl,
                options.cyber_access_program,
                Some(snapshot),
            )
        } else {
            (None, None, None, None)
        };
        let temporary = if thread.config_snapshot().await.ephemeral {
            let history = thread.ephemeral_history_for_update().await?;
            if let Some(turn) = &turn_id
                && !unfinished(&history, turn)
            {
                return None;
            }
            Some(Arc::new(TemporaryChat {
                id,
                history: Arc::new(history),
                developer_instructions: thread.config().await.developer_instructions.clone(),
            }))
        } else {
            None
        };
        let mut history_ids = Vec::new();
        if let Some(chat) = &temporary {
            let bytes = serde_json::to_vec(chat).ok()?;
            history_ids.extend(bytes.chunks(HISTORY_CHUNK).map(|_| uuid::Uuid::now_v7()));
        }
        #[cfg(unix)]
        let (response, compaction) = match &turn_id {
            Some(turn) => {
                let compact = thread.active_compaction_snapshot(turn).await.ok()?;
                let sample = thread.active_response_snapshot(turn).await.ok()?;
                match (compact, sample) {
                    (Some(_), Some(_)) => return None,
                    (Some(bytes), None) => (Some(bytes), true),
                    (None, sample) => (sample, false),
                }
            }
            None => (None, false),
        };
        #[cfg(not(unix))]
        let (response, compaction): (Option<Vec<u8>>, bool) = (None, false);
        let commands = thread.completed_commands_for_update().await?;
        let snapshot_id = snapshot.as_ref().map(|_| uuid::Uuid::now_v7());
        let command_ids = commands.iter().map(|_| uuid::Uuid::now_v7()).collect();
        Some(Self {
            id,
            turn_id,
            cache_ttl,
            program,
            snapshot_id,
            response_id: response.as_ref().map(|_| uuid::Uuid::now_v7()),
            response,
            compaction,
            command_ids,
            history_ids,
            question_id: None,
            question: None,
            voice_id: None,
            voice: None,
            temporary,
            commands,
            snapshot,
            settings: thread.thread_settings_snapshot().await,
            environment,
            extensions: thread
                .client_mcp_extensions()
                .iter()
                .map(|(key, value)| (key.to_owned(), value.clone()))
                .collect(),
            wake_root_after: None,
            clients: Vec::new(),
            children: Vec::new(),
            _launch: None,
        })
    }

    #[cfg(unix)]
    pub(in crate::handoff) async fn send_snapshots(&self, path: &std::path::Path) -> Result<()> {
        for member in self.members() {
            if let (Some(id), Some(response)) = (member.response_id, &member.response) {
                codex_app_server_transport::send_turn_snapshot(path, id, response).await?;
            }
            if let (Some(id), Some(voice)) = (member.voice_id, &member.voice) {
                codex_app_server_transport::send_turn_snapshot(path, id, voice).await?;
            }
            if let Some(chat) = &member.temporary {
                let payload = serde_json::to_vec(chat)?;
                ensure!(
                    payload.len().div_ceil(HISTORY_CHUNK) == member.history_ids.len(),
                    "Temporary chat changed during transfer"
                );
                for (&id, chunk) in member.history_ids.iter().zip(payload.chunks(HISTORY_CHUNK)) {
                    codex_app_server_transport::send_turn_snapshot(path, id, chunk).await?;
                }
            }
            if let (Some(id), Some(snapshot)) = (member.snapshot_id, &member.snapshot) {
                let payload = serde_json::to_vec(&(member.id, &member.turn_id, snapshot.vars()))?;
                codex_app_server_transport::send_turn_snapshot(path, id, &payload).await?;
            }
            if let (Some(id), Some(question)) = (member.question_id, &member.question) {
                let payload = serde_json::to_vec(&(member.id, question))?;
                codex_app_server_transport::send_turn_snapshot(path, id, &payload).await?;
            }
            for (&id, command) in member.command_ids.iter().zip(&member.commands) {
                let payload = serde_json::to_vec(&(member.id, command))?;
                codex_app_server_transport::send_turn_snapshot(path, id, &payload).await?;
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    pub(in crate::handoff) fn receive_snapshots(&mut self) -> Result<()> {
        if let Some(id) = self.response_id {
            self.response = Some(codex_app_server_transport::take_turn_snapshot(id)?.to_vec());
        }
        if let Some(id) = self.voice_id {
            self.voice = Some(codex_app_server_transport::take_turn_snapshot(id)?);
        }
        if !self.history_ids.is_empty() {
            let mut payload = Vec::new();
            for &id in &self.history_ids {
                payload.extend(codex_app_server_transport::take_turn_snapshot(id)?);
            }
            let chat: TemporaryChat = serde_json::from_slice(&payload)
                .map_err(|_| anyhow::anyhow!("Invalid temporary chat checkpoint"))?;
            ensure!(
                chat.id == self.id,
                "Temporary checkpoint belongs to another chat"
            );
            self.temporary = Some(Arc::new(chat));
        }
        if let Some(id) = self.snapshot_id {
            let payload = codex_app_server_transport::take_turn_snapshot(id)?;
            let (thread, turn, vars): (ThreadId, String, HashMap<String, String>) =
                serde_json::from_slice(&payload).context("Invalid private turn snapshot")?;
            ensure!(
                self.id == thread && self.turn_id.as_ref() == Some(&turn),
                "Private turn snapshot does not match the transfer"
            );
            self.snapshot = Some(EnvironmentSnapshot::from_vars(vars));
        }
        if let Some(id) = self.question_id {
            let payload = codex_app_server_transport::take_turn_snapshot(id)?;
            let (thread, question): (ThreadId, codex_core::PendingQuestion) =
                serde_json::from_slice(&payload)
                    .map_err(|_| anyhow::anyhow!("Invalid private question"))?;
            ensure!(
                self.id == thread
                    && self.turn_id.as_ref() == Some(&question.turn_id)
                    && question.transferable(),
                "Question does not match the transferred turn"
            );
            self.question = Some(question);
        }
        for &id in &self.command_ids {
            let payload = codex_app_server_transport::take_turn_snapshot(id)?;
            let (thread, command): (ThreadId, codex_core::CompletedCommand) =
                serde_json::from_slice(&payload).context("Invalid terminal snapshot")?;
            ensure!(
                self.id == thread,
                "Terminal snapshot belongs to another thread"
            );
            self.commands.push(command);
        }
        for child in &mut self.children {
            ensure!(child.children.is_empty(), "Expected a flat list of agents");
            child.receive_snapshots()?;
        }
        Ok(())
    }
}

pub(super) async fn release(
    processor: &MessageProcessor,
    root: &Arc<CodexThread>,
    router: &super::super::Router,
    clients: &mut Vec<ConnectionId>,
    cancel: &CancellationToken,
) -> Result<Release> {
    let threads = &processor.thread_processor;
    let manager = &threads.thread_manager;
    let id = root.startup_metadata().thread_id;
    let mut registered = HashMap::new();
    for member in manager.list_thread_ids().await {
        if let Ok(thread) = manager.get_thread(member).await
            && thread.agent_tree_id() == root.agent_tree_id()
        {
            if member != id
                && (!transferable_child(&thread)
                    || thread.multi_agent_version() != root.multi_agent_version())
            {
                return Ok(Release::Deferred(Blocker::ActiveTree));
            }
            registered.insert(member, thread);
        }
    }
    #[cfg(unix)]
    let voice = if router.live_voice
        && registered.len() == 1
        && !root.has_active_turn().await
        && !root.config_snapshot().await.ephemeral
    {
        match root.reserve_voice_for_update().await {
            Ok(voice) => voice,
            Err(_) => return Ok(Release::Deferred(Blocker::ActiveTree)),
        }
    } else {
        None
    };
    let mut captured = Vec::new();
    let mut reserved = Vec::new();
    let mut blocker = Blocker::ActiveTree;
    let outcome = manager
        .suspend_agent_tree_with_questions(root, cancel, router.live_questions, async |questions| {
            let ids: Vec<_> = questions.iter().map(|(id, _)| *id).collect();
            if ids.len() != registered.len() || cancel.is_cancelled() {
                return false;
            }
            // [ag] Finish admitted forks, settings edits and side context writes
            // before taking any member's snapshot. Buffer later requests.
            if !router.reserve_tree(&processor.turn_admission, &ids).await {
                blocker = Blocker::ClientRequest;
                return false;
            }
            reserved = ids;
            for (member, question) in questions {
                let Some(thread) = registered.get(&member) else {
                    return false;
                };
                if !manager
                    .get_thread(member)
                    .await
                    .is_ok_and(|current| Arc::ptr_eq(&current, thread))
                    || threads
                        .pending_thread_unloads
                        .lock()
                        .await
                        .contains_key(&member)
                    || match &question {
                        Some(question) => {
                            (!router.live_permissions
                                && matches!(
                                    question.action,
                                    codex_core::PendingAction::Permissions { .. }
                                ))
                                || (!router.live_command_reviews
                                    && matches!(
                                        question.action,
                                        codex_core::PendingAction::Command { .. }
                                    ))
                                || !without_interrupts(processor, member).await
                                || !crate::handoff::question::pending(
                                    &threads.outgoing,
                                    member,
                                    question,
                                )
                                .await
                        }
                        None => !requests_resolved(processor, member).await,
                    }
                {
                    return false;
                }
                let Some(mut info) = Transfer::capture(thread).await else {
                    return false;
                };
                if (info.response_id.is_some() && !router.live_responses)
                    || (info.compaction && !router.live_compaction)
                {
                    return false;
                }
                if !router.live_terminals
                    && info
                        .commands
                        .iter()
                        .any(codex_core::CompletedCommand::is_live)
                {
                    return false;
                }
                #[cfg(unix)]
                if let Some((bytes, _)) = &voice {
                    if member != id || info.turn_id.is_some() {
                        return false;
                    }
                    info.voice_id = Some(uuid::Uuid::now_v7());
                    info.voice = Some(bytes.clone());
                }
                if let Some(question) = question {
                    if info.turn_id.as_ref() != Some(&question.turn_id) {
                        return false;
                    }
                    info.question_id = Some(uuid::Uuid::now_v7());
                    info.question = Some(question);
                }
                captured.push(info);
            }
            let legacy = root.multi_agent_version() == Some(MultiAgentVersion::V1);
            let Some(owner) = captured.iter().find(|member| member.id == id) else {
                return false;
            };
            for child in captured.iter().filter(|member| member.id != id) {
                // Core restores an evicted ancestor from the root's configuration.
                let parent = registered[&child.id]
                    .session_source()
                    .parent_thread_id()
                    .and_then(|parent| captured.iter().find(|member| member.id == parent))
                    .unwrap_or(owner);
                if !can_inherit(child, parent, legacy) {
                    blocker = Blocker::ChildSettings;
                    return false;
                }
            }
            if owner.temporary.is_some() {
                // Temporary ancestors cannot be recovered from a store.
                let mut depths = HashMap::from([(id, 0usize)]);
                while depths.len() < registered.len() {
                    let before = depths.len();
                    for (&child, thread) in &registered {
                        if let Some(parent) = thread.session_source().parent_thread_id()
                            && let Some(depth) = depths.get(&parent).copied()
                            && child != id
                        {
                            depths.insert(child, depth + 1);
                        }
                    }
                    if depths.len() == before {
                        return false;
                    }
                }
                captured.sort_by_key(|member| depths[&member.id]);
            }
            if cancel.is_cancelled() {
                return false;
            }
            // Snapshot subscriptions only after resume and unsubscribe have drained.
            for info in &mut captured {
                info.clients = threads
                    .thread_state_manager
                    .subscribed_connection_ids(info.id)
                    .await;
            }
            true
        })
        .await?;
    let Some(outcome) = outcome else {
        for member in reserved {
            router
                .defer(&processor.turn_admission, member, &threads.outgoing)
                .await;
        }
        return Ok(Release::Deferred(blocker));
    };

    let index = captured
        .iter()
        .position(|member| member.id == id)
        .context("Missing migration root")?;
    let mut transfer = captured.remove(index);
    ensure!(
        transfer.turn_id == outcome.root_turn_id,
        "Root turn changed during suspension"
    );
    transfer.wake_root_after = outcome.wake_root_after;
    *clients = transfer.clients.clone();
    for child in &captured {
        ensure!(
            child.turn_id.as_ref() == outcome.child_turns.get(&child.id),
            "Child turn changed during suspension for {}",
            child.id
        );
        let thread = &registered[&child.id];
        if manager.get_thread(child.id).await.is_ok() {
            retire(processor, child.id, thread).await?;
        } else {
            threads.finalize_thread_teardown(child.id).await;
        }
    }
    transfer.children = captured;
    retire(processor, id, root).await?;
    Ok(Release::Ready(Box::new(transfer)))
}

pub(in crate::handoff) async fn load(
    processor: &MessageProcessor,
    transfer: &Transfer,
) -> Result<Vec<LoadedSuspendedAgent>> {
    load_root(processor, transfer).await?;
    let manager = &processor.thread_processor.thread_manager;
    let root = manager.get_thread(transfer.id).await?;
    let result = async {
        #[cfg(unix)]
        if let Some(voice) = &transfer.voice {
            ensure!(
                transfer.turn_id.is_none() && transfer.children.is_empty(),
                "Voice requires an idle root"
            );
            root.register_voice_for_update(voice).await?;
        }
        let mut loaded = Vec::new();
        for child in &transfer.children {
            let agent = if let Some(chat) = &child.temporary {
                let agent = manager
                    .load_temporary_update_agent(
                        &root,
                        child.id,
                        Arc::clone(&chat.history),
                        chat.developer_instructions.clone(),
                    )
                    .await?;
                agent
                    .thread
                    .thread_extension_data()
                    .insert(crate::handoff::MigratedTemporary);
                agent
            } else {
                manager.load_update_agent(&root, child.id).await?
            };
            validate(&agent.thread, child).await?;
            loaded.push(agent);
        }
        // Confirm every saved turn before starting the first one.
        for member in transfer.members() {
            let thread = manager.get_thread(member.id).await?;
            ensure!(
                !member.compaction || member.response.is_some(),
                "Missing private compaction ticket"
            );
            #[cfg(unix)]
            if let Some(response) = &member.response {
                let turn = member.turn_id.as_deref().context("Missing model turn")?;
                if member.compaction {
                    thread.restore_compaction_snapshot(turn, response).await?;
                } else {
                    thread.restore_response_snapshot(turn, response).await?;
                }
            }
            if !member.commands.is_empty() {
                thread
                    .restore_completed_commands(member.commands.clone())
                    .await?;
            }
            if let Some(turn_id) = &member.turn_id {
                if let Some(chat) = &member.temporary {
                    ensure!(
                        unfinished(&chat.history, turn_id),
                        "Cannot verify temporary turn {turn_id}"
                    );
                } else {
                    verify_turn(&thread, turn_id).await?;
                }
            }
        }
        anyhow::Ok(loaded)
    }
    .await;
    if result.is_err() {
        discard(processor, transfer.id).await?;
    }
    result
}

pub(in crate::handoff) async fn resume(
    processor: &MessageProcessor,
    transfer: &Transfer,
) -> Result<()> {
    // [ag] Keep worker output unacknowledged while rollback can still reclaim the snapshot.
    let mut terminals = Vec::new();
    for member in transfer
        .members()
        .filter(|m| m.commands.iter().any(codex_core::CompletedCommand::is_live))
    {
        terminals.push(
            processor
                .thread_processor
                .thread_manager
                .get_thread(member.id)
                .await?,
        );
    }
    let barrier = codex_core::UpdateBarrier::new();
    for member in transfer.children.iter().chain(std::iter::once(transfer)) {
        if let Err(error) = resume_member(processor, member, &barrier).await {
            barrier.abort().await;
            return Err(error);
        }
    }
    for member in transfer.members() {
        if let Some(question) = &member.question {
            let threads = &processor.thread_processor;
            let thread = threads.thread_manager.get_thread(member.id).await?;
            if let Err(error) =
                crate::handoff::question::stage(&threads.outgoing, &thread, question).await
            {
                barrier.abort().await;
                return Err(error);
            }
        }
    }
    #[cfg(unix)]
    if let Some(voice) = &transfer.voice {
        let thread = processor
            .thread_processor
            .thread_manager
            .get_thread(transfer.id)
            .await?;
        if let Err(error) = thread.resume_voice_for_update(voice).await {
            barrier.abort().await;
            return Err(error);
        }
    }
    for thread in terminals {
        thread.activate_transferred_commands().await;
    }
    barrier.commit();
    Ok(())
}
