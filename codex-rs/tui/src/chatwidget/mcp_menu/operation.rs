//! [ag] Keep a single operation active until the server reports the current settings.
use super::*;
use crate::bottom_pane::ProgressView;
use crate::motion::MotionMode;
use std::time::Duration;
use std::time::Instant;

#[cfg(test)]
mod tests;

const PROGRESS: &str = "mcp-progress";
const TIMEOUT: Duration = Duration::from_secs(30);

pub(super) async fn bounded<T, E: ToString>(
    request: impl Future<Output = Result<T, E>>,
) -> Result<T, String> {
    tokio::time::timeout(TIMEOUT, request)
        .await
        .map_err(|_| "The server did not respond in time.".to_string())?
        .map_err(|error| error.to_string())
}

pub(super) struct Operation {
    id: Uuid,
    intent: Intent,
    started: Instant,
    from_menu: bool,
    response: Option<Result<McpManageResponse, String>>,
}

impl Operation {
    fn progress(&self, motion: MotionMode, frames: crate::tui::FrameRequester) -> ProgressView {
        let (title, detail) =
            if self.response.is_some() || matches!(self.intent, Intent::RefreshStatus) {
                (
                    match &self.intent {
                        Intent::Run(_, targets) if targets.len() == 1 => {
                            format!("Refreshing MCP status for {}", render::label(&targets[0]))
                        }
                        _ => "Refreshing MCP status".into(),
                    },
                    "Checking settings, connections, and tools.",
                )
            } else if let Intent::Run(action, targets) = &self.intent {
                let target = match targets.as_slice() {
                    [one] => render::label(one),
                    many => format!("{} servers", many.len()),
                };
                match action {
                    Action::EnableUser | Action::DisableUser => (
                        format!("Saving settings for {target}"),
                        "This changes the default for projects without an override.",
                    ),
                    Action::Reconnect => (
                        format!("Reconnecting {target}"),
                        "Checking the connection in this chat.",
                    ),
                    Action::ReconnectLoaded => (
                        format!("Reconnecting {target}"),
                        "Checking connections in all loaded chats.",
                    ),
                    Action::ClearAuthentication => (
                        format!("Clearing authentication for {target}"),
                        "Removing the saved login.",
                    ),
                    _ => (
                        format!("Saving settings for {target}"),
                        "Updating this project.",
                    ),
                }
            } else {
                (
                    "Reloading MCP configuration".into(),
                    "Updating all loaded chats.",
                )
            };
        ProgressView {
            id: PROGRESS,
            title,
            detail: detail.into(),
            started: self.started,
            motion,
            frames,
        }
    }

    fn retry(&self, rows: &[Server]) -> Intent {
        let Intent::Run(action, targets) = &self.intent else {
            return self.intent.clone();
        };
        let pending = targets
            .iter()
            .filter(|target| {
                rows.iter()
                    .find(|row| &row.target == *target)
                    .is_some_and(|row| match action {
                        Action::EnableProject => row.project_enabled != Some(true),
                        Action::DisableProject => row.project_enabled != Some(false),
                        Action::Inherit => row.project_enabled.is_some(),
                        Action::EnableUser => row.user_enabled != Some(true),
                        Action::DisableUser => row.user_enabled != Some(false),
                        Action::Reconnect | Action::ReconnectLoaded => needs_attention(row.status),
                        _ => false,
                    })
            })
            .cloned()
            .collect::<Vec<_>>();
        if !pending.is_empty() {
            Intent::Run(*action, pending)
        } else if targets.iter().all(|target| rows.iter().any(|row| row.target == *target))
            && matches!(
            action,
            Action::EnableProject
                | Action::DisableProject
                | Action::Inherit
                | Action::EnableUser
                | Action::DisableUser
        ) && self.response.as_ref().is_some_and(
            |response| matches!(response, Ok(r) if !r.messages.is_empty() && !r.errors.is_empty()),
        ) {
            Intent::Reload(false)
        } else {
            Intent::RefreshStatus
        }
    }
}

impl ChatWidget {
    fn mcp_motion(&self) -> MotionMode {
        MotionMode::from_animations_enabled(
            self.local_settings.tui.animations && self.local_settings.tui.effects.progress,
        )
    }

    pub(super) fn request_mcp_list(&mut self, handle: AppServerRequestHandle, thread: ThreadId) {
        let request = Uuid::new_v4();
        self.fork.mcp_menu.pending = Some(request);
        let tx = self.app_event_tx.clone();
        tokio::spawn(async move {
            let rows = bounded(manage(&handle, thread, Action::List, vec![]))
                .await
                .map(|response| response.servers);
            send(&tx, Event::Listed(request, rows));
        });
    }

    pub(super) fn begin_mcp_operation(
        &mut self,
        intent: Intent,
        handle: AppServerRequestHandle,
        thread: ThreadId,
    ) {
        let id = Uuid::new_v4();
        let operation = Operation {
            id,
            intent: intent.clone(),
            started: Instant::now(),
            from_menu: self
                .bottom_pane
                .selection_state_for_present_view(ROOT)
                .is_some(),
            response: None,
        };
        if operation.from_menu {
            self.bottom_pane.show_view(Box::new(
                operation.progress(self.mcp_motion(), self.frame_requester()),
            ));
        }
        let menu = &mut self.fork.mcp_menu;
        menu.pending = None;
        menu.refresh_again = false;
        menu.confirmation = None;
        menu.operation = Some(operation);
        if matches!(intent, Intent::RefreshStatus) {
            self.request_mcp_list(handle, thread);
            return;
        }
        let tx = self.app_event_tx.clone();
        tokio::spawn(async move {
            let result = bounded(run(intent, &handle, thread)).await;
            send(&tx, Event::Completed(id, result));
        });
    }

    pub(super) fn mcp_operation_response(
        &mut self,
        id: Uuid,
        result: Result<McpManageResponse, String>,
        handle: AppServerRequestHandle,
        thread: ThreadId,
    ) {
        let motion = self.mcp_motion();
        let frames = self.frame_requester();
        let Some(operation) = self.fork.mcp_menu.operation.as_mut() else {
            return;
        };
        if operation.id != id || operation.response.is_some() {
            return;
        }
        operation.response = Some(result);
        self.app_event_tx.send(AppEvent::RefreshMcpCommands);
        if !operation.from_menu
            || self
                .bottom_pane
                .selection_state_for_present_view(ROOT)
                .is_none()
        {
            self.finish_mcp_operation(None);
            self.refresh_open_mcp_menu();
            return;
        }
        let view = operation.progress(motion, frames);
        self.bottom_pane
            .replace_view_if_present(PROGRESS, Box::new(view));
        self.request_mcp_list(handle, thread);
    }

    pub(super) fn finish_mcp_operation(&mut self, refresh_error: Option<String>) {
        let Some(operation) = self.fork.mcp_menu.operation.take() else {
            return;
        };
        let mut retry = if refresh_error.is_some() {
            Intent::RefreshStatus
        } else {
            operation.retry(&self.fork.mcp_menu.rows)
        };
        let (messages, mut errors) = match operation.response {
            Some(Ok(response)) => (response.messages, response.errors),
            Some(Err(error)) => (vec![], vec![error]),
            None => (vec![], vec![]),
        };
        if let Some(error) = refresh_error {
            errors.push(format!("Could not refresh MCP status. {error}"));
        }
        if !operation.from_menu
            || self
                .bottom_pane
                .selection_state_for_present_view(ROOT)
                .is_none()
        {
            self.bottom_pane.dismiss_view_by_id(PROGRESS);
            for message in messages {
                self.add_info_message(message, None);
            }
            for error in errors {
                self.add_error_message(error);
            }
            return;
        }
        if errors.is_empty()
            && let Intent::Run(action, targets) = &operation.intent
        {
            let mut disconnected = Vec::new();
            for target in targets {
                let Some(row) = self
                    .fork
                    .mcp_menu
                    .rows
                    .iter()
                    .find(|row| row.target == *target)
                else {
                    errors.push(format!(
                        "{} changed. Select the server again.",
                        render::label(target)
                    ));
                    continue;
                };
                if row.enabled
                    && matches!(row.status, Some(Status::Failed | Status::Cancelled))
                    && matches!(
                        action,
                        Action::Reconnect
                            | Action::ReconnectLoaded
                            | Action::EnableUser
                            | Action::EnableProject
                    )
                {
                    disconnected.push(target.clone());
                    errors.push(format!("{} did not connect.", render::label(target)));
                }
            }
            if !disconnected.is_empty() {
                retry = Intent::Run(Action::Reconnect, disconnected);
            }
        }
        let summary = match messages.as_slice() {
            [] if errors.is_empty() => "Updated MCP status.".into(),
            [] => String::new(),
            [one] => one.clone(),
            many => format!("{} operations succeeded.", many.len()),
        };
        let menu = &mut self.fork.mcp_menu;
        menu.notice = None;
        if errors.is_empty() {
            menu.confirmation = Some(summary);
            self.bottom_pane.dismiss_view_by_id(PROGRESS);
        } else {
            let error = render::failure(summary, errors, retry);
            self.bottom_pane
                .replace_selection_view_if_present(PROGRESS, error);
        }
    }
}
