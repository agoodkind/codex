//! [ag] Apply an operator's model selection to one running turn and its thread.

use super::*;

mod policy; // [ag]
use codex_app_server_protocol::TurnModelSwitchParams;
use codex_app_server_protocol::TurnModelSwitchResponse;
use codex_app_server_protocol::TurnModelSwitchSettings;
use policy::*;

impl TurnRequestProcessor {
    pub(crate) async fn turn_model_switch(
        &self,
        request_id: &ConnectionRequestId,
        params: TurnModelSwitchParams,
    ) -> Result<Option<ClientResponsePayload>, JSONRPCErrorError> {
        let TurnModelSwitchSettings {
            thread_id,
            collaboration_mode,
            model_provider,
            model,
            effort,
            service_tier,
        } = params.settings;
        let (_, thread) = self.load_thread(&thread_id).await?;
        self.ensure_direct_input_allowed(request_id, thread.as_ref())
            .await?;
        validate_selection(model.as_deref(), effort.is_some(), service_tier.is_some())?;
        let mut settings = self
            .build_thread_settings_overrides(
                thread.as_ref(),
                /*requirements*/ None,
                ThreadSettingsBuildParams {
                    method: "turn/model/switch",
                    collaboration_mode,
                    model,
                    effort,
                    service_tier,
                    ..Default::default()
                },
            )
            .await?;
        settings.effort = selected_effort(settings.model.is_some(), settings.effort);
        let (config, catalog);
        let provider = if let Some(id) = model_provider {
            let model = provider_model(settings.model.as_deref())?;
            (config, catalog) =
                provider_for_model(&self.config_manager, &self.thread_manager, &id, model).await?;
            Some((self.thread_manager.as_ref(), config.as_ref(), catalog))
        } else {
            self.config_manager
                .check_thread_model_provider(thread.config().await.as_ref())
                .await
                .map_err(|err| config_load_error(&err))?;
            None
        };
        thread
            .switch_turn_model(&params.turn_id, settings, provider)
            .await
            .map_err(|err| invalid_request(err.to_string()))?;
        Ok(Some(TurnModelSwitchResponse {}.into()))
    }
}
