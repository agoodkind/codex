//! [ag] Fork additions to `model_defaults`.

use super::*;

impl App {
    pub(in crate::app) async fn switch_active_model(
        &mut self,
        app_server: &mut AppServerSession,
        settings: codex_app_server_protocol::ThreadSettingsUpdateParams,
    ) -> Option<()> {
        let Some(turn_id) = self.chat_widget.model_switch_turn_id() else {
            self.chat_widget
                .add_error_message("Wait for the turn to start before switching models.".into());
            return None;
        };
        if settings.permissions.is_some()
            || settings.approval_policy.is_some()
            || settings.approvals_reviewer.is_some()
        {
            self.chat_widget.add_error_message(
                "This model requires a permission change. Select it after the turn finishes."
                    .into(),
            );
            return None;
        }
        let changed = settings.model_provider.is_some()
            || settings
                .model
                .as_deref()
                .is_some_and(|model| model != self.chat_widget.current_model())
            || settings.effort.as_ref().is_some_and(|effort| {
                Some(effort) != self.chat_widget.current_reasoning_effort().as_ref()
            })
            || settings
                .service_tier
                .as_ref()
                .is_some_and(|speed| speed.as_deref() != self.chat_widget.current_service_tier());
        let settings = codex_app_server_protocol::TurnModelSwitchSettings {
            collaboration_mode: settings.collaboration_mode.filter(|m| {
                m.mode.is_delegation() || self.chat_widget.active_mode_kind().is_delegation()
            }),
            thread_id: settings.thread_id,
            model_provider: settings.model_provider,
            model: settings.model,
            effort: settings.effort,
            service_tier: settings.service_tier,
        };
        if let Err(error) = app_server
            .switch_turn_model(turn_id.to_owned(), settings)
            .await
        {
            self.chat_widget
                .add_error_message(format!("Could not change the active model. {error}"));
            return None;
        }
        if changed {
            self.chat_widget.finish_replaced_reply();
        }
        Some(())
    }

    // [ag] Resume only after the user picks another provider in the locked chat.
    pub(in crate::app) async fn replace_missing_provider(
        &mut self,
        tui: &mut crate::tui::Tui,
        app_server: &mut AppServerSession,
        provider: String,
        model: String,
        effort: Option<ReasoningEffort>,
    ) -> Result<crate::app::AppRunControl> {
        let Some(thread_id) = self.chat_widget.thread_id() else {
            return Ok(crate::app::AppRunControl::Continue);
        };
        let settings = crate::app_server_session::ResumeModelSettings::ReplaceMissingProvider {
            provider,
            model,
            effort: effort.map(serde_json::to_value).transpose()?,
        };
        let config = self.config.clone();
        let local_settings = self.local_settings.clone();
        let thread = match Box::pin(app_server.resume_thread(
            &local_settings,
            config.clone(),
            thread_id,
            settings,
        ))
        .await
        {
            Ok(thread) => thread,
            Err(error) => {
                self.chat_widget
                    .add_error_message(format!("Could not resume the chat. {error}"));
                return Ok(crate::app::AppRunControl::Continue);
            }
        };
        let prepared = crate::app::resume_preparation::PreparedResume {
            backend_id: app_server.backend_id(),
            config,
            local_settings,
            thread,
            view: Default::default(),
            restored_blank_session: false,
        };
        Box::pin(self.activate_prepared_session(tui, app_server, prepared)).await
    }

    // [ag] The provider and its model must succeed in a single thread settings update.
    pub(in crate::app) async fn select_provider_model(
        &mut self,
        app_server: &mut AppServerSession,
        provider: String,
        model: String,
        effort: Option<ReasoningEffort>,
    ) {
        if self.active_thread_id().is_none()
            || self.active_thread_id() != self.chat_widget.thread_id()
            || app_server.thread_params_mode() == ThreadParamsMode::Cloud
            || self.chat_widget.restrict_model_picker_to_luna_reserve()
        {
            return;
        }
        let catalog = self.chat_widget.model_catalog();
        let changed = catalog.provider() != Some(provider.as_str());
        let listed = changed.then(|| catalog.catalogs.models(&Some(provider.clone())));
        if !listed
            .as_deref()
            .unwrap_or_else(|| catalog.models())
            .iter()
            .any(|preset| preset.show_in_picker && preset.model == model)
        {
            self.chat_widget
                .add_error_message("The model list changed. Reopen /model.".into());
            return;
        }
        if let Some(message) = self
            .apply_session_choice(
                app_server,
                model,
                effort,
                None,
                false,
                changed.then_some(provider),
            )
            .await
        {
            self.chat_widget.add_info_message(message, None);
        }
    }
}
