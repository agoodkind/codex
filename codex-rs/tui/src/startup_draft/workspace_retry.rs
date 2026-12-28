//! Open a local workspace with its saved identity while the app server verifies its route.

use super::StartupDraftPump;
use crate::app_server_session::AppServerSession;
use crate::app_server_session::account;
use crate::legacy_core::config::Config;
use crate::tui::Tui;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_client::TypedRequestError;
use codex_app_server_protocol::Account;
use codex_app_server_protocol::AccountSessionsListParams;
use codex_app_server_protocol::AccountSessionsResponse;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::GetAccountResponse;
use codex_app_server_protocol::RequestId;
use codex_model_provider::provider_uses_first_party_auth_path;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use color_eyre::eyre::bail;
use std::future::Future;
use std::io;
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

const ACCOUNT_CHANGED: &str =
    "The ChatGPT account or workspace changed during startup. Reopen the chat.";

#[derive(Clone, Debug)]
pub(crate) struct WorkspaceCheck {
    pub(crate) user: String,
    pub(crate) workspace: String,
    pub(crate) status: WorkspaceStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceStatus {
    Waiting,
    Ready,
    Failed(String),
}

tokio::task_local! {
    // Background bootstraps share the same account reader but require a verified response.
    static INTERACTIVE_STARTUP: ();
}

impl StartupDraftPump {
    pub(crate) async fn run_with_workspace_retry<F: Future>(
        &mut self,
        tui: &mut Tui,
        future: F,
    ) -> io::Result<F::Output> {
        self.run_until(tui, INTERACTIVE_STARTUP.scope((), future))
            .await
    }
}

impl AppServerSession {
    pub(crate) fn workspace_check(&self) -> Option<watch::Receiver<WorkspaceCheck>> {
        self.fork.workspace_check.clone()
    }

    pub(crate) fn adopt_verified_workspace(&mut self, check: &WorkspaceCheck) {
        if check.status == WorkspaceStatus::Ready
            && let Some(current) = &self.fork.workspace_check
            && current.borrow().same_verified_identity(check)
        {
            self.chatgpt_identity = Some((check.user.clone(), check.workspace.clone()));
        }
    }
}

impl WorkspaceCheck {
    fn same_verified_identity(&self, other: &Self) -> bool {
        self.status == WorkspaceStatus::Ready
            && self.user == other.user
            && self.workspace == other.workspace
    }

    fn matches(&self, response: &GetAccountResponse) -> bool {
        matches!(response.account, Some(Account::Chatgpt { .. }))
            && response.user_id.as_ref() == Some(&self.user)
            && response
                .workspace_routing
                .as_ref()
                .is_some_and(|route| route.chatgpt_account_id == self.workspace)
    }

    fn start(self, handle: AppServerRequestHandle) -> watch::Receiver<Self> {
        let (sender, receiver) = watch::channel(self);
        tokio::spawn(async move {
            let status = tokio::select! {
                biased;
                _ = sender.closed() => return,
                result = verify(&handle) => match result {
                    Ok(account) if sender.borrow().matches(&account) => WorkspaceStatus::Ready,
                    Ok(_) => WorkspaceStatus::Failed(ACCOUNT_CHANGED.into()),
                    Err(TypedRequestError::Server { source, .. }) => WorkspaceStatus::Failed(source.message),
                    Err(_) => WorkspaceStatus::Failed("Codex could not verify the workspace. Reopen the chat.".into()),
                }
            };
            sender.send_modify(|check| check.status = status);
        });
        receiver
    }
}

pub(crate) async fn read_account(
    server: &mut AppServerSession,
    config: &Config,
) -> color_eyre::Result<GetAccountResponse> {
    if INTERACTIVE_STARTUP.try_with(|_| ()).is_err() || server.uses_remote_workspace() {
        return server.read_account().await;
    }
    if config.model_provider_id != OPENAI_PROVIDER_ID
        || !provider_uses_first_party_auth_path(&config.model_provider)
        || !config.model_provider.supports_codex_backend_routes()
        || server
            .model_provider_override
            .as_deref()
            .is_some_and(|id| id != OPENAI_PROVIDER_ID)
    {
        server.fork.workspace_check = None;
        return server.read_account().await;
    }

    let handle = server.request_handle();
    let request = RequestId::String(format!("local-startup-account-{}", Uuid::new_v4()));
    let cached = account::read_account(&handle, request).await?;
    if !matches!(cached.account, Some(Account::Chatgpt { .. }))
        || cached.workspace_routing.is_some()
    {
        // Older servers already resolve the route during account/read.
        if let Some(current) = &server.fork.workspace_check
            && !current.borrow().matches(&cached)
        {
            bail!(ACCOUNT_CHANGED);
        }
        return Ok(cached);
    }

    let saved = handle
        .request_typed::<AccountSessionsResponse>(ClientRequest::AccountSessionsList {
            request_id: RequestId::String(format!("local-startup-sessions-{}", Uuid::new_v4())),
            params: AccountSessionsListParams {
                refresh_workspace_metadata: false,
            },
        })
        .await?;
    let Some(active) = saved.active_session_id else {
        // External logins require the ordinary online check.
        if server.fork.workspace_check.is_some() {
            bail!(ACCOUNT_CHANGED);
        }
        return server.read_account().await;
    };
    let Some(session) = saved
        .sessions
        .into_iter()
        .find(|s| s.is_active && s.session_id == active)
    else {
        bail!(ACCOUNT_CHANGED);
    };
    let (Some(user), Some(workspace)) = (session.user_id, session.selected_workspace_account_id)
    else {
        bail!("The active ChatGPT session is missing its user or workspace. Sign in again.");
    };
    if user.trim().is_empty()
        || workspace.trim().is_empty()
        || cached.user_id.as_ref() != Some(&user)
        || config
            .forced_chatgpt_workspace_id
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&workspace))
    {
        bail!(ACCOUNT_CHANGED);
    }
    if let Some(current) = &server.fork.workspace_check {
        let check = current.borrow();
        if check.user != user || check.workspace != workspace {
            bail!(ACCOUNT_CHANGED);
        }
    } else {
        let check = WorkspaceCheck {
            user,
            workspace,
            status: WorkspaceStatus::Waiting,
        };
        server.fork.workspace_check = Some(check.start(handle));
    }
    Ok(cached)
}

async fn verify(handle: &AppServerRequestHandle) -> Result<GetAccountResponse, TypedRequestError> {
    loop {
        let request = RequestId::String(format!("startup-account-{}", Uuid::new_v4()));
        let result = account::read_account(handle, request).await;
        let Some(delay) = result.as_ref().err().and_then(retry_delay) else {
            return result;
        };
        tokio::time::sleep(delay).await;
    }
}

fn retry_delay(error: &TypedRequestError) -> Option<Duration> {
    let TypedRequestError::Server { method, source } = error else {
        return None;
    };
    if method != "account/read" || source.code != -32603 {
        return None;
    }
    let data = source.data.as_ref()?;
    if data.get("reason")? != "workspaceNetworkUnavailable" {
        return None;
    }
    let millis = data.get("retryAfterMs")?.as_u64()?;
    (1..=15_000)
        .contains(&millis)
        .then(|| Duration::from_millis(millis))
}

#[cfg(test)]
mod tests;
