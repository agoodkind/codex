//! [ag] Execution of the nine daemon-owned cross-chat tools.

use std::time::Duration;

use codex_app_server_protocol::FunctionCallOutputKind;
use codex_app_server_protocol::SortDirection;
use codex_app_server_protocol::ThreadHistoryMode;
use codex_app_server_protocol::ThreadItemEntry;
use codex_app_server_protocol::ThreadItemsListParams;
use codex_app_server_protocol::ThreadListParams;
use codex_app_server_protocol::ThreadReadParams;
use codex_app_server_protocol::ThreadSetNameParams;
use codex_app_server_protocol::ThreadSortKey;
use codex_app_server_protocol::ThreadStatus;
use codex_app_server_protocol::ThreadTurnsListParams;
use codex_app_server_protocol::TurnItemsView;
use codex_app_server_protocol::TurnStatus;
use codex_chat_tools::arguments::ArchiveArguments;
use codex_chat_tools::arguments::CreateArguments;
use codex_chat_tools::arguments::ForkArguments;
use codex_chat_tools::arguments::ListArguments;
pub(super) use codex_chat_tools::arguments::MAX_INPUT_BYTES;
pub(super) use codex_chat_tools::arguments::MAX_LIST_LIMIT;
pub(super) use codex_chat_tools::arguments::MAX_OUTPUT_CHARS;
pub(super) use codex_chat_tools::arguments::MAX_READ_TURN_LIMIT;
pub(super) use codex_chat_tools::arguments::MAX_WAIT_TARGETS;
pub(super) use codex_chat_tools::arguments::MAX_WAIT_TIMEOUT_MS;
use codex_chat_tools::arguments::ReadArguments;
use codex_chat_tools::arguments::SendArguments;
use codex_chat_tools::arguments::TitleArguments;
use codex_chat_tools::arguments::WaitArguments;
use codex_chat_tools::arguments::WaitTargets;
use codex_chat_tools::arguments::parse_arguments;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) use codex_chat_tools::arguments::validate_prompt;
use codex_chat_tools::wait;
use codex_core::NotSubmittedReason;
use codex_core::StartIfIdleSubmission;
use codex_core::TurnInput;
use codex_core::TurnInputRequest;
use codex_core::TurnInputSubmission;
use codex_protocol::ThreadId;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::ThreadSettingsOverrides;
use codex_protocol::turn_input::AnnotatedResponseItem;
use codex_protocol::turn_input::ResponseItemAnnotations;
use futures::future::FutureExt;
use serde_json::Value;
use serde_json::json;
use tokio::time::Instant;

use super::DaemonThreadsHandles;
use super::NAMESPACE;
use super::response;

pub(crate) struct ToolOutput {
    pub(crate) text: String,
    pub(crate) success: bool,
}

pub(crate) async fn execute(
    handles: &DaemonThreadsHandles,
    caller_thread_id: ThreadId,
    caller_turn_id: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> ToolOutput {
    match execute_inner(
        handles,
        caller_thread_id,
        caller_turn_id,
        tool_name,
        arguments,
    )
    .await
    .and_then(response::serialize)
    {
        Ok(text) => ToolOutput {
            text,
            success: true,
        },
        Err(error) => ToolOutput {
            text: response::truncate(&error, response::MAX_ERROR_CHARS),
            success: false,
        },
    }
}

async fn execute_inner(
    handles: &DaemonThreadsHandles,
    caller_thread_id: ThreadId,
    caller_turn_id: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let caller_id_str = caller_thread_id.to_string();
    match tool_name {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        "list_claude_sessions" | "send_message_to_claude" => {
            super::claude::execute(handles, caller_thread_id, tool_name, arguments)
                .await
                .map_err(|error| error.to_string())
        }
        "list_threads" | "list_archived_threads" => {
            let arguments: ListArguments = parse_arguments(arguments)?;
            let archived = tool_name == "list_archived_threads";
            let limit = arguments.limit(archived)?;
            let list = handles
                .thread_processor
                .daemon_list_threads(ThreadListParams {
                    include_attached_threads: false,
                    current_account_only: true,
                    included_thread_ids: None,
                    excluded_thread_ids: None,
                    attached_to_thread_id: None,
                    originators: None,
                    cursor: arguments.cursor,
                    limit: Some(limit),
                    sort_key: Some(ThreadSortKey::UpdatedAt),
                    sort_direction: Some(SortDirection::Desc),
                    model_providers: Some(Vec::new()),
                    source_kinds: None,
                    archived: Some(archived),
                    section_id: None,
                    project_id: None,
                    cwd: None,
                    use_state_db_only: true,
                    search_term: None,
                    parent_thread_id: None,
                    ancestor_thread_id: None,
                })
                .await
                .map_err(|err| err.message)?;
            Ok(response::list(&list.data, archived, list.next_cursor))
        }
        "read_thread" => {
            let arguments: ReadArguments = parse_arguments(arguments)?;
            let (turn_limit, output_chars) = arguments.limits()?;
            let thread = handles
                .thread_processor
                .daemon_read_thread(ThreadReadParams {
                    thread_id: arguments.thread_id.clone(),
                    include_turns: false,
                })
                .await
                .map_err(|err| err.message)?
                .thread;
            let paginated = thread.history_mode == ThreadHistoryMode::Paginated;
            let (turns, next_cursor) = if paginated {
                let page = handles
                    .thread_processor
                    .daemon_list_turns(ThreadTurnsListParams {
                        thread_id: arguments.thread_id.clone(),
                        defer_images: false,
                        cursor: arguments.cursor.clone(),
                        limit: Some(turn_limit),
                        sort_direction: Some(SortDirection::Desc),
                        items_view: Some(TurnItemsView::NotLoaded),
                    })
                    .await
                    .map_err(|err| err.message)?;
                let turns = futures::future::try_join_all(page.data.into_iter().map(|mut turn| {
                    let thread_processor = &handles.thread_processor;
                    let thread_id = &arguments.thread_id;
                    async move {
                        let items = thread_processor
                            .daemon_list_items(ThreadItemsListParams {
                                thread_id: thread_id.clone(),
                                defer_images: false,
                                turn_id: Some(turn.id.clone()),
                                cursor: None,
                                limit: Some(response::READ_ITEMS_PER_TURN),
                                sort_direction: Some(SortDirection::Desc),
                                defer_output: None,
                            })
                            .await
                            .map_err(|err| err.message)?;
                        turn.items = items
                            .data
                            .into_iter()
                            .rev()
                            .map(|entry| entry.item)
                            .collect();
                        Ok::<_, String>(turn)
                    }
                }))
                .await?;
                (turns, page.next_cursor)
            } else {
                let full = handles
                    .thread_processor
                    .daemon_read_thread(ThreadReadParams {
                        thread_id: arguments.thread_id.clone(),
                        include_turns: true,
                    })
                    .await
                    .map_err(|err| err.message)?
                    .thread;
                response::page(&full.turns, arguments.cursor.as_deref(), turn_limit)?
            };
            Ok(response::read(
                &thread,
                &turns,
                next_cursor,
                turn_limit,
                arguments.include_outputs == Some(true),
                output_chars,
            ))
        }
        "create_thread" => {
            let arguments: CreateArguments = parse_arguments(arguments)?;
            let (prompt, title) = arguments.prepare(&caller_id_str)?;
            let _permit = handles
                .turn_admission
                .admit()
                .map_err(|_| "server is draining".to_string())?;
            let (new_thread_id, new_thread) = handles
                .thread_processor
                .daemon_create_thread(caller_thread_id, arguments.model, title)
                .await
                .map_err(|err| err.message)?;
            let input = delegation_turn_input("create_thread", prompt);
            let request = TurnInputRequest::new(input);
            match new_thread.start_or_steer_turn(request).await {
                Ok(
                    TurnInputSubmission::Started { .. }
                    | TurnInputSubmission::Steered { .. }
                    | TurnInputSubmission::Accepted,
                ) => Ok(json!({"threadId": new_thread_id.to_string()})),
                Ok(TurnInputSubmission::NotSubmitted { reason }) => Err(format!(
                    "Could not start background thread {new_thread_id}: {reason:?}"
                )),
                Err(err) => Err(format!(
                    "Could not start background thread {new_thread_id}: {err}"
                )),
            }
        }
        "fork_thread" => {
            let arguments: ForkArguments = parse_arguments(arguments)?;
            let target_id_str = arguments.thread_id.unwrap_or_else(|| caller_id_str.clone());
            let target_id = ThreadId::from_string(&target_id_str)
                .map_err(|err| format!("invalid threadId: {err}"))?;
            let thread = handles
                .thread_processor
                .daemon_read_thread(ThreadReadParams {
                    thread_id: target_id.to_string(),
                    include_turns: false,
                })
                .await
                .map_err(|err| err.message)?
                .thread;
            let before_turn_id = if target_id == caller_thread_id {
                caller_turn_id.map(str::to_string)
            } else if matches!(thread.status, ThreadStatus::Active { .. }) {
                let turns = if thread.history_mode == ThreadHistoryMode::Paginated {
                    handles
                        .thread_processor
                        .daemon_list_turns(ThreadTurnsListParams {
                            thread_id: target_id.to_string(),
                            defer_images: false,
                            cursor: None,
                            limit: Some(1),
                            sort_direction: Some(SortDirection::Desc),
                            items_view: Some(TurnItemsView::NotLoaded),
                        })
                        .await
                        .map_err(|err| err.message)?
                        .data
                } else {
                    handles
                        .thread_processor
                        .daemon_read_thread(ThreadReadParams {
                            thread_id: target_id.to_string(),
                            include_turns: true,
                        })
                        .await
                        .map_err(|err| err.message)?
                        .thread
                        .turns
                };
                turns
                    .into_iter()
                    .find(|turn| turn.status == TurnStatus::InProgress)
                    .map(|turn| turn.id)
            } else {
                None
            };
            let forked_id = handles
                .thread_processor
                .daemon_fork_thread(target_id, before_turn_id)
                .await
                .map_err(|err| err.message)?;
            Ok(json!({
                "environment": {"type": "same-directory"},
                "sourceThreadId": target_id.to_string(),
                "threadId": forked_id.to_string(),
                "continuation": "The fork contains completed history only. If the source thread was running, the active turn and unfinished response are not in the child. Send a follow-up message to threadId only if the task requires work to continue there."
            }))
        }
        "send_message_to_thread" => {
            let arguments: SendArguments = parse_arguments(arguments)?;
            let prompt = arguments.prepare(&caller_id_str)?;
            let target_id = ThreadId::from_string(&arguments.thread_id)
                .map_err(|err| format!("invalid threadId: {err}"))?;
            let _permit = handles
                .turn_admission
                .admit()
                .map_err(|_| "server is draining".to_string())?;
            let target = handles
                .thread_processor
                .daemon_ensure_thread_loaded(target_id)
                .await
                .map_err(|err| err.message)?;
            crate::request_processors::ensure_direct_input_allowed_for_daemon(target.as_ref())
                .await
                .map_err(|err| err.message)?;
            let input = delegation_turn_input("send_message_to_thread", prompt);
            let mut request = TurnInputRequest::new(input.clone());
            if let Some(model) = arguments.model.clone() {
                request = request.with_thread_settings(ThreadSettingsOverrides {
                    model: Some(model),
                    ..Default::default()
                });
            }
            if arguments.queue_when_busy == Some(true) {
                match target.start_turn_if_idle(request).await {
                    Ok(StartIfIdleSubmission::Started { turn_id, .. }) => Ok(json!({
                        "threadId": target_id.to_string(),
                        "queued": false,
                        "turnId": turn_id
                    })),
                    Ok(StartIfIdleSubmission::NotSubmitted {
                        reason: NotSubmittedReason::NotIdle | NotSubmittedReason::PendingTriggerTurn,
                    }) => {
                        if target.config_snapshot().await.ephemeral {
                            return Err(
                                "ephemeral tasks do not support queueing messages while busy"
                                    .to_string(),
                            );
                        }
                        let queue = handles.queue_service.as_deref().ok_or_else(|| {
                            "message queue is unavailable on this daemon".to_string()
                        })?;
                        let queued = queue
                            .enqueue_delegated_item(target_id, input, arguments.model)
                            .await
                            .map_err(|err| err.to_string())?;
                        Ok(json!({
                            "threadId": target_id.to_string(),
                            "queued": true,
                            "queuedSubmissionId": queued.id
                        }))
                    }
                    Ok(StartIfIdleSubmission::NotSubmitted { reason }) => Err(format!(
                        "Could not deliver message to thread {target_id}: {reason:?}"
                    )),
                    Err(err) => Err(err.to_string()),
                }
            } else {
                match target.start_or_steer_turn(request).await {
                    Ok(
                        TurnInputSubmission::Started { .. }
                        | TurnInputSubmission::Steered { .. }
                        | TurnInputSubmission::Accepted,
                    ) => Ok(json!({"threadId": target_id.to_string()})),
                    Ok(TurnInputSubmission::NotSubmitted { reason }) => Err(format!(
                        "Could not deliver message to thread {target_id}: {reason:?}"
                    )),
                    Err(err) => Err(err.to_string()),
                }
            }
        }
        "set_thread_title" => {
            let arguments: TitleArguments = parse_arguments(arguments)?;
            let (thread_id, title) = arguments.into_parts(caller_id_str)?;
            handles
                .thread_processor
                .daemon_set_thread_name(ThreadSetNameParams {
                    thread_id: thread_id.clone(),
                    name: title.clone(),
                })
                .await
                .map_err(|err| err.message)?;
            Ok(json!({"threadId": thread_id, "title": title}))
        }
        "set_thread_archived" => {
            let arguments: ArchiveArguments = parse_arguments(arguments)?;
            let thread_id = arguments.target(&caller_id_str)?;
            handles
                .thread_processor
                .daemon_set_thread_archived(thread_id.clone(), arguments.archived)
                .await
                .map_err(|err| err.message)?;
            Ok(json!({"threadId": thread_id, "archived": arguments.archived}))
        }
        "wait_threads" => {
            let arguments: WaitArguments = parse_arguments(arguments)?;
            let timeout_ms = arguments.timeout()?;
            let mut unique_targets = WaitTargets::default();
            let mut target_watchers = Vec::with_capacity(arguments.targets.len());
            for target in &arguments.targets {
                if let Some(target_uuid) =
                    unique_targets.insert(&target.thread_id, caller_thread_id)?
                {
                    target_watchers.push(handles.thread_watch_manager.subscribe(target_uuid).await);
                }
            }
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let snapshot_deadline = if timeout_ms == 0 {
                Instant::now() + Duration::from_secs(/*secs*/ 5)
            } else {
                deadline
            };
            loop {
                let mut polls = Vec::with_capacity(arguments.targets.len());
                let mut errors = Vec::new();
                let mut wake = None;
                for (index, target) in arguments.targets.iter().enumerate() {
                    let now = Instant::now();
                    let target_deadline = now
                        + snapshot_deadline.saturating_duration_since(now)
                            / (arguments.targets.len() - index) as u32;
                    match tokio::time::timeout_at(
                        target_deadline,
                        handles
                            .thread_processor
                            .daemon_read_thread(ThreadReadParams {
                                thread_id: target.thread_id.clone(),
                                include_turns: false,
                            }),
                    )
                    .await
                    {
                        Ok(Ok(read)) => {
                            let thread = read.thread;
                            let latest_turn = if thread.history_mode == ThreadHistoryMode::Paginated
                            {
                                tokio::time::timeout_at(
                                    target_deadline,
                                    handles.thread_processor.daemon_list_turns(
                                        ThreadTurnsListParams {
                                            thread_id: thread.id.clone(),
                                            defer_images: false,
                                            cursor: None,
                                            limit: Some(1),
                                            sort_direction: Some(SortDirection::Desc),
                                            items_view: Some(TurnItemsView::Summary),
                                        },
                                    ),
                                )
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .and_then(|page| page.data.into_iter().next())
                            } else {
                                tokio::time::timeout_at(
                                    target_deadline,
                                    handles
                                        .thread_processor
                                        .daemon_read_thread(ThreadReadParams {
                                            thread_id: thread.id.clone(),
                                            include_turns: true,
                                        }),
                                )
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .and_then(|response| response.thread.turns.into_iter().next_back())
                            };
                            let latest_items = if let Some(turn) = &latest_turn {
                                tokio::time::timeout_at(
                                    target_deadline,
                                    handles.thread_processor.daemon_list_items(
                                        ThreadItemsListParams {
                                            thread_id: thread.id.clone(),
                                            defer_images: false,
                                            turn_id: Some(turn.id.clone()),
                                            cursor: None,
                                            limit: Some(response::READ_ITEMS_PER_TURN),
                                            sort_direction: Some(SortDirection::Desc),
                                            defer_output: None,
                                        },
                                    ),
                                )
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .map(|page| page.data)
                                .or_else(|| {
                                    Some(
                                        turn.items
                                            .iter()
                                            .rev()
                                            .take(response::READ_ITEMS_PER_TURN as usize)
                                            .cloned()
                                            .map(|item| ThreadItemEntry {
                                                turn_id: turn.id.clone(),
                                                output_deferred: false,
                                                started_at_ms: item.started_at_ms,
                                                completed_at_ms: item.completed_at_ms,
                                                item,
                                            })
                                            .collect(),
                                    )
                                })
                            } else {
                                None
                            };
                            let (poll, reason) = wait::poll(
                                &thread,
                                latest_turn.as_ref(),
                                latest_items.as_deref(),
                                target.after_cursor.as_deref(),
                            )?;
                            polls.push(poll);
                            wake = reason;
                            if wake.is_some() {
                                break;
                            }
                        }
                        Ok(Err(err)) => errors
                            .push(json!({"threadId": target.thread_id, "message": err.message})),
                        Err(_) => errors.push(json!({
                            "threadId": target.thread_id,
                            "message": "Timed out while reading task status"
                        })),
                    }
                }
                if wake.is_some() || polls.is_empty() || Instant::now() >= deadline {
                    return Ok(wait::result(
                        wake.is_none()
                            && (!polls.is_empty()
                                || (timeout_ms > 0 && Instant::now() >= deadline)),
                        wake,
                        polls,
                        errors,
                    ));
                }
                let refresh_at = deadline.min(Instant::now() + Duration::from_secs(/*secs*/ 1));
                if target_watchers.is_empty() {
                    tokio::time::sleep_until(refresh_at).await;
                } else {
                    let any_change = futures::future::select_all(
                        target_watchers.iter_mut().map(|rx| rx.changed().boxed()),
                    );
                    let _ = tokio::time::timeout_at(refresh_at, any_change).await;
                }
                if Instant::now() >= deadline {
                    return Ok(wait::result(/*timed_out*/ true, wake, polls, errors));
                }
            }
        }
        tool => Err(format!("Unsupported daemon chat tool: {tool}")),
    }
}

pub(super) fn delegation_turn_input(tool_name: &str, prompt: String) -> TurnInput {
    TurnInput::AnnotatedResponseItem(AnnotatedResponseItem {
        item: ResponseItem::FunctionCallOutput {
            id: None,
            call_id: None,
            name: Some(tool_name.to_string()),
            namespace: Some(NAMESPACE.to_string()),
            output: FunctionCallOutputPayload {
                body: FunctionCallOutputBody::Text(prompt),
                success: None,
            },
            internal_chat_message_metadata_passthrough: None,
        },
        annotations: ResponseItemAnnotations {
            retain: true,
            kind: Some(FunctionCallOutputKind::Delegation),
        },
    })
}
