//! [ag] Resolve settings for the terminal's directory alongside independent startup reads.

use super::ClientResponsePayload;
use super::JSONRPCErrorError;
use super::MessageProcessor;
use super::internal_error;
use codex_app_server_protocol::ConfigReadParams;
use codex_app_server_protocol::GetAccountParams;
use codex_app_server_protocol::HooksListParams;
use codex_app_server_protocol::ModelListParams;
use codex_app_server_protocol::ModelProviderListParams;
use codex_app_server_protocol::TuiBootstrapParams;
use codex_app_server_protocol::TuiBootstrapResponse;

impl MessageProcessor {
    pub(super) async fn tui_bootstrap(
        &self,
        params: TuiBootstrapParams,
    ) -> Result<TuiBootstrapResponse, JSONRPCErrorError> {
        let hooks = HooksListParams {
            cwds: vec![params.cwd.clone().into()],
            ..Default::default()
        };
        let settings = ConfigReadParams {
            cwd: Some(params.cwd),
            include_layers: params.include_layers,
            exclude_origins: Some(true),
        };

        let catalogs = async {
            let providers = self
                .config_processor
                .model_provider_list(ModelProviderListParams {})
                .await?;
            let request = ModelListParams {
                model_provider: Some(providers.default_provider_id.clone()),
                include_hidden: Some(true),
                ..Default::default()
            };
            let (models, ready) = tokio::join!(
                self.catalog_processor.model_list(request),
                self.catalog_processor.ready_provider_models(&providers),
            );
            let Some(ClientResponsePayload::ModelList(models)) = models? else {
                return Err(internal_error("Missing default model catalog"));
            };
            Ok((providers, models, ready))
        };
        let account = async {
            if !params.include_account {
                return Ok(None);
            }
            let response = self
                .account_processor
                .get_account(GetAccountParams {
                    refresh_token: false,
                })
                .await?;
            let Some(ClientResponsePayload::GetAccount(account)) = response else {
                return Err(internal_error("Missing startup account"));
            };
            Ok(Some(account))
        };
        let (settings, requirements, account, hooks, modes, (providers, models, ready)) = tokio::try_join!(
            Box::pin(self.config_processor.read(settings)),
            self.config_processor.config_requirements_read(),
            Box::pin(account),
            Box::pin(self.catalog_processor.hooks_list(hooks)),
            self.catalog_processor
                .collaboration_mode_list(Default::default()),
            Box::pin(catalogs),
        )?;
        let Some(ClientResponsePayload::HooksList(hooks)) = hooks else {
            return Err(internal_error("Missing startup hook inventory"));
        };
        let Some(ClientResponsePayload::CollaborationModeList(modes)) = modes else {
            return Err(internal_error("Missing startup collaboration modes"));
        };
        Ok(TuiBootstrapResponse {
            settings: Box::new(settings),
            requirements: Box::new(requirements),
            account,
            hooks,
            modes,
            providers,
            models,
            ready,
        })
    }
}
