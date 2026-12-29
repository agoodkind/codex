//! [ag] Daemon-internal thread helpers used by the in-process `codex_threads` MCP server.

use super::*;
use codex_app_server_protocol::ClientResponsePayload;
use codex_app_server_protocol::ThreadListRows;
use codex_app_server_protocol::TurnsPage;

impl ThreadRequestProcessor {
    pub(crate) async fn daemon_list_threads(
        &self,
        params: ThreadListParams,
    ) -> Result<ThreadListResponse, JSONRPCErrorError> {
        self.thread_list_response_inner(params).await
    }

    pub(crate) async fn daemon_read_thread(
        &self,
        params: ThreadReadParams,
    ) -> Result<ThreadReadResponse, JSONRPCErrorError> {
        self.thread_read_response_inner(params).await
    }

    pub(crate) async fn daemon_list_turns(
        &self,
        params: ThreadTurnsListParams,
    ) -> Result<TurnsPage, JSONRPCErrorError> {
        let payload = self
            .thread_turns_list_response_inner(params, /*experimental_api_enabled*/ true)
            .await?;
        let ClientResponsePayload::ThreadTurnsList(page) = payload else {
            return Err(internal_error("unexpected thread/turns/list response"));
        };
        let data = match page.data {
            ThreadListRows::Original(turns) => turns.into_iter().map(|entry| entry.turn).collect(),
            ThreadListRows::Projected(_) => {
                return Err(internal_error(
                    "unexpected projected response for non-deferred turn listing",
                ));
            }
        };
        Ok(TurnsPage {
            data,
            next_cursor: page.next_cursor,
            backwards_cursor: page.backwards_cursor,
        })
    }

    pub(crate) async fn daemon_list_items(
        &self,
        params: ThreadItemsListParams,
    ) -> Result<ThreadItemsListResponse, JSONRPCErrorError> {
        self.thread_items_list_response_inner(params).await
    }

    pub(crate) async fn daemon_set_thread_name(
        &self,
        params: ThreadSetNameParams,
    ) -> Result<ThreadSetNameResponse, JSONRPCErrorError> {
        let (response, notification) = self.thread_set_name_response_inner(params).await?;
        if let Some(notification) = notification {
            self.outgoing
                .send_server_notification(ServerNotification::ThreadNameUpdated(notification))
                .await;
        }
        Ok(response)
    }

    pub(crate) async fn daemon_set_thread_archived(
        &self,
        thread_id: String,
        archived: bool,
    ) -> Result<(), JSONRPCErrorError> {
        let _thread_list_state_permit = self.acquire_thread_list_state_permit().await?;
        if archived {
            let (_, archived_thread_ids) = self
                .thread_archive_response(ThreadArchiveParams { thread_id })
                .await?;
            for archived_id in archived_thread_ids {
                self.outgoing
                    .send_server_notification(ServerNotification::ThreadArchived(
                        ThreadArchivedNotification {
                            thread_id: archived_id,
                        },
                    ))
                    .await;
            }
        } else {
            let (_, unarchived_thread_ids) = self
                .thread_unarchive_response(ThreadUnarchiveParams { thread_id })
                .await?;
            for unarchived_id in unarchived_thread_ids {
                self.outgoing
                    .send_server_notification(ServerNotification::ThreadUnarchived(
                        ThreadUnarchivedNotification {
                            thread_id: unarchived_id.to_string(),
                        },
                    ))
                    .await;
            }
        }
        Ok(())
    }

    pub(crate) async fn daemon_ensure_thread_loaded(
        &self,
        thread_id: ThreadId,
    ) -> Result<Arc<CodexThread>, JSONRPCErrorError> {
        if let Ok(thread) = self.thread_manager.get_thread(thread_id).await {
            let thread_state = self.thread_state_manager.thread_state(thread_id).await;
            super::thread_lifecycle::ensure_listener_task_running(
                self.listener_task_context(),
                thread_id,
                Arc::clone(&thread),
                thread_state,
            )
            .await?;
            return Ok(thread);
        }
        let recovery = Arc::new(daemon_continuation::DaemonRecovery::load_only());
        let params = ThreadResumeParams {
            thread_id: thread_id.to_string(),
            exclude_turns: true,
            ..Default::default()
        };
        self.thread_resume(
            ThreadResumeTarget::DaemonRecovery(recovery),
            params,
            None,
            None,
            ClientMcpExtensions::default(),
        )
        .await?;
        let thread = self
            .thread_manager
            .get_thread(thread_id)
            .await
            .map_err(|err| internal_error(format!("failed to load target thread: {err}")))?;
        let thread_state = self.thread_state_manager.thread_state(thread_id).await;
        super::thread_lifecycle::ensure_listener_task_running(
            self.listener_task_context(),
            thread_id,
            Arc::clone(&thread),
            thread_state,
        )
        .await?;
        Ok(thread)
    }

    pub(crate) async fn daemon_create_thread(
        &self,
        source_thread_id: ThreadId,
        model_override: Option<String>,
        title: Option<String>,
    ) -> Result<(ThreadId, Arc<CodexThread>), JSONRPCErrorError> {
        let source_summary = self
            .thread_read_response_inner(ThreadReadParams {
                thread_id: source_thread_id.to_string(),
                include_turns: false,
            })
            .await?
            .thread;
        if source_summary.ephemeral {
            return Err(invalid_request(
                "ephemeral tasks cannot create inspectable background tasks",
            ));
        }
        let source_snapshot = match self.thread_manager.get_thread(source_thread_id).await {
            Ok(source) => Some(source.config_snapshot().await),
            Err(_) => None,
        };
        let cwd_path = source_snapshot
            .as_ref()
            .map(|snapshot| snapshot.cwd().to_path_buf())
            .unwrap_or_else(|| source_summary.cwd.as_path().to_path_buf());
        let model_provider = source_snapshot
            .as_ref()
            .map(|snapshot| snapshot.model_provider_id.clone())
            .unwrap_or_else(|| source_summary.model_provider.clone());
        let model = model_override.or_else(|| {
            source_snapshot
                .as_ref()
                .map(|snapshot| snapshot.model.clone())
        });
        let mut typesafe_overrides = ConfigOverrides {
            model,
            model_provider: (!model_provider.is_empty()).then_some(model_provider),
            cwd: Some(cwd_path.clone()),
            ephemeral: Some(false),
            ..Default::default()
        };
        if let Some(snapshot) = source_snapshot.as_ref() {
            typesafe_overrides.approval_policy = Some(snapshot.approval_policy);
            typesafe_overrides.approvals_reviewer = Some(snapshot.approvals_reviewer);
            typesafe_overrides.service_tier = Some(snapshot.service_tier.clone());
            typesafe_overrides.personality = snapshot.personality;
        }
        let mut config = self
            .config_manager
            .load_for_cwd(None, typesafe_overrides, Some(cwd_path))
            .await
            .map_err(|err| config_load_error(&err))?;
        if let Some(snapshot) = source_snapshot.as_ref() {
            config.model_reasoning_effort = snapshot.reasoning_effort.clone();
        }
        let history_mode = (source_summary.history_mode
            == codex_app_server_protocol::ThreadHistoryMode::Paginated
            && self.thread_store.supports_paginated_history_lists())
        .then_some(ThreadHistoryMode::Paginated);
        let environment_requests = self
            .thread_manager
            .default_environment_requests(&config.cwd, &config.workspace_roots);
        let project_id = source_summary.project_id.clone();
        let daybreak_enabled = source_summary.daybreak_enabled;
        let reserved_thread_id = stage_pending_thread_metadata(
            self.thread_manager.as_ref(),
            self.thread_store.as_ref(),
            StoreThreadMetadataPatch {
                project_id: project_id.clone().map(Some),
                daybreak_enabled,
                ..Default::default()
            },
            "codex_threads/create_thread",
        )
        .await?;
        let thread_id = reserved_thread_id
            .unwrap_or_else(|| self.thread_manager.reserve_thread_id());
        let mut start_options = offline_history::start_options(config, self.offline_history);
        start_options.reserved_thread_id = Some(thread_id);
        let new_thread = self
            .thread_manager
            .start_thread(StartThreadOptions {
                initial_history: InitialHistory::New,
                history_mode,
                environments: Some(environment_requests),
                ..start_options
            })
            .await;
        let NewThread {
            thread_id, thread, ..
        } = match new_thread {
            Ok(new_thread) => new_thread,
            Err(err) => {
                self.thread_state_manager
                    .remove_thread_state(thread_id)
                    .await;
                remove_pending_thread_metadata(self.thread_store.as_ref(), reserved_thread_id)
                    .await;
                return Err(internal_error(format!("error creating thread: {err}")));
            }
        };
        let thread_state = self.thread_state_manager.thread_state(thread_id).await;
        super::thread_lifecycle::ensure_listener_task_running(
            self.listener_task_context(),
            thread_id,
            Arc::clone(&thread),
            thread_state,
        )
        .await?;
        let config_snapshot = thread.config_snapshot().await;
        let mut api_thread = build_thread_from_loaded_snapshot(&thread, &config_snapshot)?;
        api_thread.project_id = project_id;
        api_thread.daybreak_enabled = daybreak_enabled;
        self.thread_watch_manager
            .upsert_thread_silently(&api_thread.id)
            .await;
        api_thread.status = resolve_thread_status(
            self.thread_watch_manager
                .loaded_status_for_thread(&api_thread.id)
                .await,
            /*has_in_progress_turn*/ false,
        );
        self.outgoing
            .send_server_notification(ServerNotification::ThreadStarted(
                thread_started_notification(api_thread),
            ))
            .await;
        if let Some(title) = title
            && let Err(error) = self
                .daemon_set_thread_name(ThreadSetNameParams {
                    thread_id: thread_id.to_string(),
                    name: title,
                })
                .await
        {
            tracing::warn!(%thread_id, ?error, "failed to name background task");
        }
        Ok((thread_id, thread))
    }

    pub(crate) async fn daemon_fork_thread(
        &self,
        source_thread_id: ThreadId,
        before_turn_id: Option<String>,
    ) -> Result<ThreadId, JSONRPCErrorError> {
        let source_summary = self
            .thread_read_response_inner(ThreadReadParams {
                thread_id: source_thread_id.to_string(),
                include_turns: false,
            })
            .await?
            .thread;
        let source_stored = self
            .read_stored_thread_for_resume(
                &source_thread_id.to_string(),
                None,
                /*include_history*/ false,
            )
            .await?;
        let loaded_parent = self.thread_manager.get_thread(source_thread_id).await.ok();
        let paginated_source = source_stored.history_mode == ThreadHistoryMode::Paginated;
        let mut prepared_fork = if paginated_source {
            let boundary = match before_turn_id.as_deref() {
                Some(turn_id) => codex_thread_store::ForkBoundary::BeforeTurn(turn_id.to_string()),
                None => codex_thread_store::ForkBoundary::Latest,
            };
            Some(
                self.thread_store
                    .prepare_fork(codex_thread_store::PrepareForkParams {
                        thread_id: source_thread_id,
                        boundary,
                    })
                    .await
                    .map_err(|err| match err {
                        ThreadStoreError::InvalidRequest { message } => invalid_request(message),
                        ThreadStoreError::ThreadNotFound { thread_id } => {
                            invalid_request(format!("no rollout found for thread id {thread_id}"))
                        }
                        err => internal_error(format!("failed to prepare paginated fork: {err}")),
                    })?,
            )
        } else {
            None
        };
        let history_items = if let Some(prepared) = prepared_fork.as_ref() {
            Arc::clone(&prepared.model_context)
        } else {
            let mut full_stored = self
                .read_stored_thread_for_resume(
                    &source_thread_id.to_string(),
                    None,
                    /*include_history*/ true,
                )
                .await?;
            let items = full_stored
                .history
                .take()
                .map(|history| history.items)
                .ok_or_else(|| {
                    internal_error(format!(
                        "thread {source_thread_id} did not include persisted history"
                    ))
                })?;
            let items = match before_turn_id.as_deref() {
                Some(turn_id) => truncate_rollout_before_turn_id(items, turn_id)
                    .map_err(|err| core_thread_write_error("truncate thread for fork", err))?,
                None => items,
            };
            Arc::new(items)
        };
        let cwd = source_stored.cwd.clone();
        let mut typesafe_overrides = ConfigOverrides {
            cwd: Some(cwd.clone()),
            ephemeral: source_summary.ephemeral.then_some(true),
            ..Default::default()
        };
        if let Some(parent) = loaded_parent.as_ref() {
            let snapshot = parent.config_snapshot().await;
            typesafe_overrides.model_provider = Some(snapshot.model_provider_id);
            typesafe_overrides.model = Some(snapshot.model);
            typesafe_overrides.approval_policy = Some(snapshot.approval_policy);
            typesafe_overrides.approvals_reviewer = Some(snapshot.approvals_reviewer);
            typesafe_overrides.service_tier = Some(snapshot.service_tier);
            typesafe_overrides.personality = snapshot.personality;
        } else if !source_stored.model_provider.is_empty() {
            typesafe_overrides.model_provider = Some(source_stored.model_provider.clone());
            typesafe_overrides.model = source_stored.model.clone();
        }
        let config = self
            .config_manager
            .load_for_cwd(None, typesafe_overrides, Some(cwd))
            .await
            .map_err(|err| config_load_error(&err))?;
        let inherited_preview = if let Some(preview) = prepared_fork
            .as_mut()
            .and_then(|fork| fork.preview_before_compaction.take())
        {
            preview
        } else if !source_stored.preview.is_empty() && before_turn_id.is_none() {
            source_stored.preview.clone()
        } else {
            preview_from_rollout_items(&history_items)
        };
        let reserved_thread_id = if config.ephemeral {
            None
        } else {
            stage_pending_thread_metadata(
                self.thread_manager.as_ref(),
                self.thread_store.as_ref(),
                StoreThreadMetadataPatch {
                    preview: (!inherited_preview.is_empty()).then(|| inherited_preview.clone()),
                    project_id: source_stored.project_id.clone().map(Some),
                    daybreak_enabled: source_summary.daybreak_enabled,
                    ..Default::default()
                },
                "codex_threads/fork_thread",
            )
            .await?
        };
        let fork_options = StartThreadOptions {
            reserved_thread_id,
            ..StartThreadOptions::new(config)
        };
        let new_thread = if let Some(prepared) = prepared_fork {
            self.thread_manager
                .fork_prepared_thread(
                    fork_options,
                    prepared,
                    codex_thread_store::InheritedHistoryVisibility::Full,
                )
                .await
        } else {
            self.thread_manager
                .fork_thread_from_history(
                    ForkSnapshot::Interrupted,
                    fork_options,
                    InitialHistory::Resumed(ResumedHistory {
                        history_revision: None,
                        conversation_id: source_thread_id,
                        history: history_items,
                        rollout_path: source_stored.rollout_path,
                    }),
                )
                .await
        };
        let NewThread {
            thread_id,
            thread: forked_thread,
            ..
        } = match new_thread {
            Ok(new_thread) => new_thread,
            Err(err) => {
                remove_pending_thread_metadata(self.thread_store.as_ref(), reserved_thread_id)
                    .await;
                return Err(internal_error(format!("error forking thread: {err}")));
            }
        };
        let thread_state = self.thread_state_manager.thread_state(thread_id).await;
        super::thread_lifecycle::ensure_listener_task_running(
            self.listener_task_context(),
            thread_id,
            Arc::clone(&forked_thread),
            thread_state,
        )
        .await?;
        let config_snapshot = forked_thread.config_snapshot().await;
        let mut api_thread = build_thread_from_loaded_snapshot(&forked_thread, &config_snapshot)?;
        api_thread.project_id = source_stored.project_id;
        api_thread.daybreak_enabled = source_summary.daybreak_enabled;
        self.thread_watch_manager
            .upsert_thread_silently(&api_thread.id)
            .await;
        api_thread.status = resolve_thread_status(
            self.thread_watch_manager
                .loaded_status_for_thread(&api_thread.id)
                .await,
            /*has_in_progress_turn*/ false,
        );
        self.outgoing
            .send_server_notification(ServerNotification::ThreadStarted(
                thread_started_notification(api_thread),
            ))
            .await;
        Ok(thread_id)
    }
}
