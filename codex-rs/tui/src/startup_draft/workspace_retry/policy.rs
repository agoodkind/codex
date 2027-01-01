use super::ACCOUNT_CHANGED;
use super::WorkspaceCheck;
use super::WorkspaceStatus;
use codex_app_server_client::TypedRequestError;
use codex_app_server_protocol::Account;
use codex_app_server_protocol::AccountSessionsResponse;
use codex_app_server_protocol::GetAccountResponse;
use color_eyre::eyre::bail;
use std::time::Duration;

impl WorkspaceCheck {
    pub(super) fn same_verified_identity(&self, other: &Self) -> bool {
        self.status == WorkspaceStatus::Ready
            && self.user == other.user
            && self.workspace == other.workspace
    }

    pub(super) fn matches(&self, response: &GetAccountResponse) -> bool {
        matches!(response.account, Some(Account::Chatgpt { .. }))
            && response.user_id.as_ref() == Some(&self.user)
            && response
                .workspace_routing
                .as_ref()
                .is_some_and(|route| route.chatgpt_account_id == self.workspace)
    }
}

pub(super) enum Verification {
    Online,
    Checking,
    Start(WorkspaceCheck),
}

pub(super) fn verify_saved(
    saved: AccountSessionsResponse,
    cached: &GetAccountResponse,
    allowed: Option<&[String]>,
    current: Option<&WorkspaceCheck>,
) -> color_eyre::Result<Verification> {
    let Some(active) = saved.active_session_id else {
        // External logins require the ordinary online check.
        if current.is_some() {
            bail!(ACCOUNT_CHANGED);
        }
        return Ok(Verification::Online);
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
        || allowed.is_some_and(|allowed| !allowed.contains(&workspace))
    {
        bail!(ACCOUNT_CHANGED);
    }
    if let Some(check) = current {
        if check.user != user || check.workspace != workspace {
            bail!(ACCOUNT_CHANGED);
        }
        Ok(Verification::Checking)
    } else {
        Ok(Verification::Start(WorkspaceCheck {
            user,
            workspace,
            status: WorkspaceStatus::Waiting,
        }))
    }
}

pub(super) fn retry_delay(error: &TypedRequestError) -> Option<Duration> {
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
