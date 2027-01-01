//! Local history only needs the cached login. Model requests still require discovery.

use super::*;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_model_provider::ProviderAccount;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

#[derive(Debug, Default)]
pub(crate) struct StartupAccount {
    pending_owner: Mutex<Option<u64>>,
    local_owner: OnceLock<u64>,
    verified: AtomicBool,
}

impl StartupAccount {
    pub(crate) fn local_owner(&self) -> Option<u64> {
        self.local_owner.get().copied()
    }

    pub(crate) fn use_local_catalog(&self) -> bool {
        self.local_owner().is_some() && !self.verified.load(Ordering::Relaxed)
    }
    fn allows_saved_input(&self, message_id: Option<&str>, current: impl FnOnce() -> u64) -> bool {
        let saved = message_id.is_some_and(|id| id.starts_with("offline-"));
        !saved || (self.verified.load(Ordering::Relaxed) && self.local_owner() == Some(current()))
    }
}

impl AccountRequestProcessor {
    // Recheck the login when each saved message starts. A later turn can follow an account switch.
    pub(crate) fn check_saved_input(
        &self,
        request: &ClientRequest,
        startup: &StartupAccount,
    ) -> Result<(), JSONRPCErrorError> {
        let message = match request {
            ClientRequest::TurnStart { params, .. } => params.client_user_message_id.as_deref(),
            ClientRequest::TurnSteer { params, .. } => params.client_user_message_id.as_deref(),
            _ => None,
        };
        if !startup.allows_saved_input(message, || {
            self.auth_manager
                .auth_change_state_receiver()
                .borrow()
                .owner_generation
        }) {
            return Err(invalid_request(
                "Reopen the chat with its original account and workspace before sending.",
            ));
        }
        Ok(())
    }

    pub(crate) fn local_startup_read(
        &self,
        client: Option<&str>,
        request: &ClientRequest,
        startup: &StartupAccount,
    ) -> bool {
        if client != Some("codex-tui") {
            return false;
        }
        match request {
            ClientRequest::GetAccount {
                request_id: RequestId::String(id),
                params,
            } => {
                !params.refresh_token
                    && id.starts_with("local-startup-account-")
                    && self
                        .local_startup_account()
                        .is_ok_and(|account| account.is_some())
            }
            ClientRequest::AccountSessionsList {
                request_id: RequestId::String(id),
                params,
            } => {
                !params.refresh_workspace_metadata
                    && id.starts_with("local-startup-sessions-")
                    && startup.local_owner().is_some()
            }
            _ => false,
        }
    }

    pub(crate) async fn read_terminal_account(
        &self,
        params: GetAccountParams,
        client: Option<&str>,
        id: &RequestId,
        startup: &StartupAccount,
    ) -> Result<Option<ClientResponsePayload>, JSONRPCErrorError> {
        let startup_id = match id {
            RequestId::String(id) if client == Some("codex-tui") && !params.refresh_token => {
                id.as_str()
            }
            _ => "",
        };
        if startup_id.starts_with("local-startup-account-")
            && let Some((owner, response)) = self.local_startup_account()?
        {
            if *startup.local_owner.get_or_init(|| owner) != owner {
                return Err(invalid_request("The account changed during startup."));
            }
            return Ok(Some(response.into()));
        }
        if !startup_id.starts_with("startup-account-") {
            return self.get_account(params, None).await;
        }
        let changes = self.auth_manager.auth_change_state_receiver();
        let check_owner = || {
            if startup
                .local_owner()
                .is_some_and(|owner| owner != changes.borrow().owner_generation)
            {
                return Err(invalid_request("The account changed during startup."));
            }
            Ok(())
        };
        check_owner()?;
        let result = self.get_account(params, Some(&startup.pending_owner)).await;
        check_owner()?;
        if result.is_ok() && startup.local_owner().is_some() {
            startup.verified.store(true, Ordering::Relaxed);
        }
        result
    }

    fn local_startup_account(
        &self,
    ) -> Result<Option<(u64, GetAccountResponse)>, JSONRPCErrorError> {
        let info = &self.config.model_provider;
        if !codex_core::LocalStartupCatalog::applies(&self.config) {
            return Ok(None);
        }
        let changes = self.auth_manager.auth_change_state_receiver();
        let owner = changes.borrow().owner_generation;
        let Some(auth @ CodexAuth::Chatgpt(_)) = self.auth_manager.auth_cached() else {
            return Ok(None);
        };
        if auth.get_account_id().is_none_or(|id| id.is_empty()) {
            return Ok(None);
        }
        let state = create_model_provider(info.clone(), Some(Arc::clone(&self.auth_manager)))
            .account_state()
            .map_err(|error| invalid_request(error.to_string()))?;
        if !matches!(state.account, Some(ProviderAccount::Chatgpt { .. })) {
            return Ok(None);
        }
        if changes.borrow().owner_generation != owner {
            return Err(invalid_request("The account changed during startup."));
        }
        Ok(Some((
            owner,
            GetAccountResponse {
                account: state.account.map(Account::from),
                user_id: auth.get_chatgpt_user_id(),
                requires_openai_auth: state.requires_openai_auth,
                workspace_routing: None,
            },
        )))
    }
}
