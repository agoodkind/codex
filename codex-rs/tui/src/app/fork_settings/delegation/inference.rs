use super::App;
use crate::app_event::AppEvent;
use crate::app_server_session::AppServerSession;
use crate::backend_id::BackendId;
use crate::temporary_structured_request::TemporaryStructuredThreadOptions;
use crate::temporary_structured_request::TemporaryThreadKind;
use crate::temporary_structured_request::run_temporary_structured_turn_with_timeout;
use crate::temporary_structured_request::start_temporary_thread;
use crate::temporary_structured_request::unsubscribe_temporary_thread;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ServerNotification;
use codex_protocol::ThreadId;
use codex_protocol::config_types::CollaborationMode;
use codex_protocol::config_types::ModeKind;
use codex_protocol::config_types::Settings;
use color_eyre::eyre::WrapErr;
use color_eyre::eyre::eyre;
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TEAM_SETUP_TURN_TIMEOUT: Duration = Duration::from_secs(120);

impl App {
    pub(super) fn run_setup_request(
        &mut self,
        server: &AppServerSession,
        id: Uuid,
        prompt: String,
        schema: Value,
        cancel: CancellationToken,
    ) {
        let request_handle = server.request_handle();
        let events = self.app_event_tx.clone();
        let view_id = self.chat_widget.view_id().clone();
        if matches!(request_handle, AppServerRequestHandle::Cloud(_)) {
            events.send(AppEvent::TeamSetupFinished {
                view_id,
                id,
                thread_id: None,
                result: Err(
                    "Codex Cloud does not support guided team setup. Create the team manually."
                        .to_string(),
                ),
            });
            return;
        }

        let kind = TemporaryThreadKind::TeamSetup;
        let target = self.current_team_target();
        let default_effort = target
            .reasoning_effort
            .is_none()
            .then(|| CollaborationMode {
                mode: ModeKind::Default,
                settings: Settings {
                    model: target.model.clone(),
                    reasoning_effort: None,
                    developer_instructions: None,
                },
            });
        let options = TemporaryStructuredThreadOptions {
            kind,
            model: target.model,
            model_provider: target.provider,
            cwd: self.chat_widget.config_ref().cwd.display().to_string(),
            active_permission_profile: None,
        };
        let usage = (self.chat_widget.fork.background_usage.clone(), "Team Setup");
        let backend_id = server.backend_id();
        tokio::spawn(async move {
            let mut thread_id = None;
            let result = async {
                if cancel.is_cancelled() {
                    return Err(eyre!("Team setup request canceled."));
                }
                let temporary_id = start_temporary_thread(&request_handle, options)
                    .await
                    .wrap_err("Could not start a temporary thread for team setup.")?
                    .thread
                    .id;
                let parsed_id = match ThreadId::from_string(&temporary_id) {
                    Ok(parsed_id) => parsed_id,
                    Err(error) => {
                        unsubscribe_temporary_thread(&request_handle, temporary_id).await;
                        return Err(
                            eyre!(error).wrap_err("Team setup received an invalid thread ID.")
                        );
                    }
                };
                thread_id = Some(parsed_id);

                let (run, registration) = oneshot::channel();
                events.send(AppEvent::TeamSetupStarted {
                    id,
                    backend_id,
                    thread_id: parsed_id,
                    run,
                });
                let notifications = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(eyre!("Team setup request canceled.")),
                    registration = registration => {
                        registration.wrap_err("Could not register the temporary team setup thread.")
                    }
                };
                match notifications {
                    Ok(notifications) => {
                        let mut params =
                            kind.turn_params(temporary_id, prompt, schema, target.reasoning_effort);
                        params.environments = Some(Vec::new());
                        params.collaboration_mode = default_effort;
                        run_temporary_structured_turn_with_timeout(
                            request_handle,
                            params,
                            notifications,
                            cancel,
                            Some(usage),
                            TEAM_SETUP_TURN_TIMEOUT,
                        )
                        .await
                    }
                    Err(error) => {
                        unsubscribe_temporary_thread(&request_handle, temporary_id).await;
                        Err(error)
                    }
                }
            }
            .await;

            events.send(AppEvent::TeamSetupFinished {
                view_id,
                id,
                thread_id,
                result: result.map_err(|error| format!("{error:#}")),
            });
        });
    }

    pub(in crate::app) fn register_setup_request(
        &mut self,
        backend_id: BackendId,
        thread_id: ThreadId,
        run: oneshot::Sender<mpsc::UnboundedReceiver<ServerNotification>>,
    ) {
        if run.is_closed() || !self.backend_registry.observe(backend_id, thread_id) {
            return;
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        if run.send(receiver).is_ok() {
            self.threads
                .temporary_structured_requests
                .insert(thread_id, (TemporaryThreadKind::TeamSetup, sender));
        }
    }

    pub(in crate::app) fn remove_setup_request(&mut self, thread_id: ThreadId) {
        let requests = &mut self.threads.temporary_structured_requests;
        if requests
            .get(&thread_id)
            .is_some_and(|(kind, _)| *kind == TemporaryThreadKind::TeamSetup)
        {
            requests.remove(&thread_id);
        }
    }
}

#[cfg(test)]
#[path = "ag_inference_tests.rs"]
mod tests;
