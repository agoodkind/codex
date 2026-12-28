//! Apply the picker's account rules to both direct resume and pending local chats.

use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(super) struct OfflineHistory {
    use_local_catalog: bool,
}

pub(super) fn start_options(config: Config, history: Option<OfflineHistory>) -> StartThreadOptions {
    let mut options = StartThreadOptions::new(config);
    if history.is_some_and(|local| local.use_local_catalog)
        && codex_core::LocalStartupCatalog::applies(&options.config)
    {
        options
            .thread_extension_init
            .insert(codex_core::LocalStartupCatalog);
    }
    options
}

impl ThreadRequestProcessor {
    pub(crate) fn for_local_history(
        &self,
        startup: &crate::request_processors::account_processor::StartupAccount,
    ) -> Cow<'_, Self> {
        if startup.local_owner().is_none() {
            return Cow::Borrowed(self);
        }
        let mut local = self.clone();
        local.offline_history = Some(OfflineHistory {
            use_local_catalog: startup.use_local_catalog(),
        });
        Cow::Owned(local)
    }

    async fn check_local_owner(&self, stored: &StoredThread) -> Result<(), JSONRPCErrorError> {
        let changes = self.auth_manager.auth_change_state_receiver();
        let generation = changes.borrow().owner_generation;
        let Some(account) = self.local_history_account(true) else {
            return Ok(());
        };
        let id = stored.thread_id;
        if !account
            .includes(
                &self.config.codex_home,
                id,
                stored.rollout_path.as_deref(),
                &[id],
                &mut None,
            )
            .await
            || changes.borrow().owner_generation != generation
        {
            return Err(invalid_request(
                "Sign in with the original account and workspace to open this chat.",
            ));
        }
        Ok(())
    }

    pub(super) async fn check_offline_history(
        &self,
        stored: &StoredThread,
    ) -> Result<(), JSONRPCErrorError> {
        if self.offline_history.is_some() {
            self.check_local_owner(stored).await?;
        }
        Ok(())
    }

    pub(crate) async fn save_offline_chat(
        &self,
        connection: ConnectionId,
        owner: Option<u64>,
        params: &ThreadReadParams,
    ) -> Result<Option<ClientResponsePayload>, JSONRPCErrorError> {
        let changes = self.auth_manager.auth_change_state_receiver();
        let current = || owner == Some(changes.borrow().owner_generation);
        let id = ThreadId::from_string(&params.thread_id)
            .map_err(|_| invalid_request("Select a valid chat to save."))?;
        if params.include_turns
            || !current()
            || !self.thread_store.as_any().is::<LocalThreadStore>()
            || !self
                .thread_state_manager
                .subscribed_connection_ids(id)
                .await
                .contains(&connection)
        {
            return Err(invalid_request(
                "Open this local chat with the original account before saving.",
            ));
        }
        let thread = self
            .thread_manager
            .get_thread(id)
            .await
            .map_err(|_| invalid_request("Open this chat before saving."))?;
        if thread.config_snapshot().await.ephemeral {
            return Err(invalid_request(
                "Temporary chats cannot save offline messages.",
            ));
        }
        let state = self
            .state_db
            .as_ref()
            .ok_or_else(|| internal_error("Local chat indexing is unavailable."))?;
        if !current() {
            return Err(invalid_request("The account changed before saving."));
        }
        self.thread_store
            .persist_thread(id, PersistContext::Standard)
            .await
            .map_err(|error| thread_store_mutation_error("save offline chat", error))?;
        let stored = self
            .read_stored_thread_for_resume(&params.thread_id, None, false)
            .await?;
        self.check_local_owner(&stored).await?;
        // Persist creates the rollout before the first turn creates its index entry.
        if state
            .get_thread(id)
            .await
            .map_err(|error| internal_error(format!("Cannot read the queued chat index: {error}")))?
            .is_none()
        {
            let path = stored
                .rollout_path
                .as_deref()
                .ok_or_else(|| internal_error("The queued chat has no local history file."))?;
            reconcile_rollout(
                Some(state),
                path,
                &self.config.model_provider_id,
                None,
                &[],
                None,
                None,
            )
            .await;
        }
        // The picker excludes empty previews. Keep the queued draft out of history.
        let updated = state
            .set_thread_preview_if_empty(id, "Queued message")
            .await
            .map_err(|error| internal_error(format!("Cannot index the queued chat: {error}")))?;
        if !updated
            && state
                .get_thread(id)
                .await
                .map_err(|error| {
                    internal_error(format!("Cannot read the queued chat index: {error}"))
                })?
                .is_none()
        {
            return Err(internal_error(
                "The local index does not contain this chat.",
            ));
        }
        let response = self.thread_read_response_inner(params.clone()).await?;
        if !current() {
            return Err(invalid_request("The account changed while saving."));
        }
        Ok(Some(response.into()))
    }
}
