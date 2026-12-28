//! [ag] Fork additions to `model_defaults`.

use super::*;

impl App {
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
