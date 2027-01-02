//! [ag] Run a cancellable interview and hand an unsaved recommendation to the team editor.

use super::*;
use crate::app_server_session::ModelQuery;
use crate::app_server_session::list_models;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::RequestId;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::recommendation::{self, ModelChoice, Recommendation};
use codex_settings::subagent::setup::{self, Catalog, Interview, Step};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::{CancellationToken, DropGuard};
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct TeamSetup {
    request: String,
    catalog: Catalog,
    interview: Interview,
    prefilled: bool,
    changes: Vec<String>,
    proposal: Option<Recommendation>,
    pending: Option<(Uuid, DropGuard)>,
}

impl TeamSetup {
    pub(super) fn team_labels(&self) -> ui::TeamLabels {
        self.catalog.team_labels()
    }

    // A revision can request a different provider from the initial choice.
    fn choices(&self) -> &[ModelChoice] {
        let models = &self.catalog.models;
        if self.changes.is_empty()
            && let Some(provider) = &self.interview.answers.providers
            && let Some(start) = models
                .iter()
                .position(|m| m.provider_name.eq_ignore_ascii_case(provider))
        {
            let count = models[start..]
                .iter()
                .take_while(|m| m.provider_name.eq_ignore_ascii_case(provider))
                .count();
            return &models[start..start + count];
        }
        models
    }
}

impl App {
    pub(super) fn team_setup_step(&mut self, server: &AppServerSession, step: Step) {
        if let Step::Start(request) = step {
            self.chat_widget
                .dismiss_provider_view(crate::config_panel::CONFIG_VIEW_ID);
            self.chat_widget.fork.team_setup = Some(Box::new(TeamSetup {
                prefilled: request.is_empty(),
                request,
                ..Default::default()
            }));
            self.continue_setup(server);
            return;
        }
        let Some(state) = self.chat_widget.fork.team_setup.as_mut() else {
            return;
        };
        state.pending = None;
        match step {
            Step::Start(_) => unreachable!(),
            Step::Cancel => {
                self.cancel_team_setup();
                return;
            }
            Step::Previous => {
                if state.proposal.is_some() {
                    state.changes.pop();
                    self.review_setup();
                    return;
                }
                if state.interview.previous().is_none() {
                    self.cancel_team_setup();
                    return;
                }
            }
            Step::Answer(question, answer) => state.interview.answer(question, answer),
            Step::Review => {
                self.review_setup();
                return;
            }
            Step::Custom(question) => {
                let tx = self.app_event_tx.clone();
                let title = question.map_or("What should Codex change?", setup::Question::title);
                let mut prompt = CustomPromptView::new(
                    title.into(),
                    "Type an answer".into(),
                    String::new(),
                    None,
                    Box::new(move |text| {
                        let step = match question {
                            Some(question) => Step::Answer(question, text),
                            None => Step::Revise(text),
                        };
                        tx.send(AppEvent::ForkSetting(ui::event(Action::Setup(step))));
                    }),
                )
                .with_submit_label("continue")
                .with_back_button();
                prompt.set_keymap_bindings(&self.keymap);
                self.chat_widget.show_bottom_pane_view(Box::new(prompt));
                return;
            }
            Step::Revise(change) => state.changes.push(change),
            Step::Retry => {}
        }
        self.continue_setup(server);
    }

    fn cancel_team_setup(&mut self) {
        self.chat_widget.fork.team_setup = None;
        let Some(origin) = self.chat_widget.fork.setup_origin.take() else {
            return;
        };
        let action = match *origin {
            TeamList::Chat(_)
                if self.chat_widget.fork.delegation_panel.is_some()
                    && self.local_settings.delegation.normalized().teams.is_empty() =>
            {
                Action::ReturnToPanel(0)
            }
            list => list.open(0),
        };
        self.app_event_tx
            .send(AppEvent::ForkSetting(ui::event(action)));
    }

    pub(super) fn return_guided_team(&mut self, team: Team, _level: CoordinationLevel) -> bool {
        let origin = self.chat_widget.fork.setup_origin.take();
        let action = match origin.as_deref() {
            Some(TeamList::Chat(mode)) => Action::Apply(*mode, team),
            Some(TeamList::Plan(thread, _, access)) => {
                Action::ReturnToPlanTeams(*thread, Some(team), *access)
            }
            _ => return false,
        };
        self.app_event_tx
            .send(AppEvent::ForkSetting(ui::event(action)));
        true
    }

    fn review_setup(&mut self) {
        if let Some(state) = self.chat_widget.fork.team_setup.as_ref()
            && let Some(proposal) = state.proposal.as_ref()
        {
            let view = setup::review(
                proposal,
                self.local_settings.delegation.normalized().teams.len(),
                &state.team_labels(),
            );
            self.chat_widget
                .show_selection_view(fork::delegation_view(view));
        }
    }

    fn continue_setup(&mut self, server: &AppServerSession) {
        let config = self.local_settings.delegation.clone();
        let Some(state) = self.chat_widget.fork.team_setup.as_mut() else {
            return;
        };
        let id = Uuid::new_v4();
        let cancel = CancellationToken::new();
        if state.catalog.models.is_empty() {
            state.pending = Some((id, cancel.clone().drop_guard()));
            let handle = server.request_handle();
            let tx = self.chat_widget.event_sender().clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    result = discover(&handle) => tx.send(AppEvent::TeamSetupCatalog { id, result }),
                }
            });
            self.chat_widget
                .show_selection_view(fork::delegation_view(setup::waiting(
                    "Checking Available Models…",
                )));
            return;
        }
        let (title, prompt, schema) = if !state.prefilled {
            (
                "Reading Preferences…",
                recommendation::prefill_prompt(&state.request),
                recommendation::prefill_schema(),
            )
        } else if let Some(question) = state.interview.next_question() {
            let view = state.interview.question(question, &state.catalog);
            self.chat_widget
                .show_selection_view(fork::delegation_view(view));
            return;
        } else {
            (
                "Preparing a Team Recommendation…",
                recommendation::prompt(
                    &state.interview.answers,
                    &state.request,
                    &state.changes,
                    &config,
                    state.choices(),
                    state.proposal.as_ref(),
                ),
                recommendation::schema(),
            )
        };
        state.pending = Some((id, cancel.clone().drop_guard()));
        self.chat_widget
            .show_selection_view(fork::delegation_view(setup::waiting(title)));
        self.run_setup_request(server, id, prompt, schema, cancel);
    }

    pub(in crate::app) fn team_setup_pending(&self, id: Uuid) -> bool {
        self.chat_widget
            .fork
            .team_setup
            .as_ref()
            .and_then(|state| state.pending.as_ref())
            .is_some_and(|(pending, _)| *pending == id)
            && self
                .chat_widget
                .selected_index_for_present_view(setup::WAITING)
                .is_some()
    }

    fn finish_setup_wait(&mut self, id: Uuid) -> Option<&mut TeamSetup> {
        if !self.team_setup_pending(id) {
            return None;
        }
        self.chat_widget.dismiss_provider_view(setup::WAITING);
        let state = self.chat_widget.fork.team_setup.as_deref_mut()?;
        state.pending = None;
        Some(state)
    }

    pub(in crate::app) fn team_setup_catalog(
        &mut self,
        server: &AppServerSession,
        id: Uuid,
        result: Result<Catalog, String>,
    ) {
        let Some(state) = self.finish_setup_wait(id) else {
            return;
        };
        match result {
            Ok(catalog) => {
                state.catalog = catalog;
                self.continue_setup(server);
            }
            Err(error) => self
                .chat_widget
                .show_selection_view(fork::delegation_view(setup::failed(error))),
        }
    }

    pub(in crate::app) fn finish_setup_in_view(
        &mut self,
        server: &AppServerSession,
        view_id: crate::backend_id::ThreadViewId,
        id: Uuid,
        thread_id: Option<ThreadId>,
        result: Result<String, String>,
    ) {
        if let Some(thread_id) = thread_id {
            self.remove_setup_request(thread_id);
        }
        if self.chat_widget.view_id() != &view_id {
            self.app_event_tx.send(AppEvent::ThreadViewEvent {
                view_id: view_id.clone(),
                event: Box::new(AppEvent::TeamSetupFinished {
                    view_id,
                    id,
                    thread_id: None,
                    result,
                }),
            });
            return;
        }
        let config = self.local_settings.delegation.normalized();
        let Some(state) = self.finish_setup_wait(id) else {
            return;
        };
        let result = result.and_then(|response| {
            if !state.prefilled {
                state.interview.answers =
                    recommendation::parse_answers(&response).map_err(|e| e.to_string())?;
                state.prefilled = true;
                Ok(false)
            } else {
                let proposal = recommendation::parse(&response, state.choices(), &config)
                    .map_err(|e| e.to_string())?;
                state.proposal = Some(proposal);
                Ok(true)
            }
        });
        match result {
            Ok(true) => self.review_setup(),
            Ok(false) => self.continue_setup(server),
            Err(error) => self
                .chat_widget
                .show_selection_view(fork::delegation_view(setup::failed(error))),
        }
    }
}

async fn discover(handle: &AppServerRequestHandle) -> Result<Catalog, String> {
    let page = timeout(
        Duration::from_secs(10),
        provider::rpc::list_providers(handle),
    )
    .await
    .map_err(|_| "Checking providers timed out. Check the connection and try again.")??;
    let providers = page
        .data
        .into_iter()
        .filter(AppServerSession::picker_eligible);
    let mut catalog = Catalog::default();
    let requests = providers.map(|provider| async move {
        let models = list_models(
            handle,
            RequestId::String(Uuid::new_v4().to_string()),
            Some(provider.id.clone()),
            ModelQuery::Refresh,
            Some(Duration::from_secs(10)),
        )
        .await;
        (provider, models)
    });
    for (provider, models) in futures::future::join_all(requests).await {
        let name = provider
            .group
            .filter(|g| !g.trim().is_empty())
            .unwrap_or(provider.name);
        let Ok(models) = models else {
            catalog.unavailable.push(name);
            continue;
        };
        catalog
            .models
            .extend(
                models
                    .into_iter()
                    .filter(ui::eligible_model)
                    .map(|model| ModelChoice {
                        provider_name: name.clone(),
                        provider: provider.id.clone(),
                        model,
                    }),
            );
    }
    catalog
        .models
        .sort_by_cached_key(|choice| choice.provider_name.to_ascii_lowercase());
    if catalog.models.is_empty() {
        return Err("Codex could not find any models for Agent Teams. Check the provider accounts and try again.".into());
    }
    Ok(catalog)
}
