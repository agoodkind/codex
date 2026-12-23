//! [ag] Fork additions to `background_requests`.

use super::*;

// [ag] Older servers can ignore the requested provider and return ChatGPT limits.
pub(in crate::app) fn matches_provider_usage(
    response: &GetAccountRateLimitsResponse,
    provider_id: &str,
) -> bool {
    let limits = &response.rate_limits;
    provider_id != codex_model_provider_info::OPENAI_PROVIDER_ID
        && limits.limit_id.as_deref() == Some(provider_id)
        && limits.limit_name.is_some()
        && response.account_id.is_none()
        && limits.plan_type.is_none()
        && (limits.individual_limit.is_some()
            || limits.primary.is_some()
            || limits.secondary.is_some())
}

impl App {
    pub(in crate::app) fn read_provider_usage(
        &self,
        app_server: &AppServerSession,
        request_id: Uuid,
        provider_id: String,
    ) {
        let handle = app_server.request_handle();
        let tx = self.app_event_tx.clone();
        tokio::spawn(async move {
            let params = GetAccountRateLimitsParams {
                provider_id: Some(provider_id.clone()),
                exclude_reset_credit_details: true,
                ..Default::default()
            };
            let request = handle.request_typed::<GetAccountRateLimitsResponse>(
                ClientRequest::GetAccountRateLimits {
                    request_id: RequestId::String(format!("provider-usage-{}", Uuid::new_v4())),
                    params: Some(params),
                },
            );
            let result = match tokio::time::timeout(RATE_LIMIT_RESET_REQUEST_TIMEOUT, request).await
            {
                Ok(Ok(response))
                    if provider_id == codex_model_provider_info::OPENAI_PROVIDER_ID
                        && response
                            .rate_limits
                            .individual_limit
                            .as_ref()
                            .is_none_or(|limit| {
                                limit.unit != codex_app_server_protocol::SpendControlUnit::Usd
                            }) =>
                {
                    Ok(response)
                }
                Ok(Ok(response)) if matches_provider_usage(&response, &provider_id) => Ok(response),
                _ => Err(RateLimitReadError::UsageUnavailable),
            };
            tx.send(AppEvent::ProviderUsageRead {
                request_id,
                provider_id,
                result,
            });
        });
    }
}
