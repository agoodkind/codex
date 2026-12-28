//! Keep the interactive startup draft active while the server schedules workspace checks.

use super::StartupDraftInitialScreen;
use super::StartupDraftPump;
use crate::app_server_session::AppServerSession;
use crate::app_server_session::account;
use crate::tui::Tui;
use codex_app_server_client::TypedRequestError;
use codex_app_server_protocol::GetAccountResponse;
use codex_app_server_protocol::RequestId;
use std::future::Future;
use std::io;
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

pub(super) const WAITING: &str = "Waiting for network";

tokio::task_local! {
    // Only a startup operation with an active input pump can wait indefinitely.
    static NETWORK_WAIT: watch::Sender<bool>;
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

pub(crate) async fn read_account(
    server: &mut AppServerSession,
) -> color_eyre::Result<GetAccountResponse> {
    let Ok(waiting) = NETWORK_WAIT.try_with(Clone::clone) else {
        return server.read_account().await;
    };
    let handle = server.request_handle();
    loop {
        let request = RequestId::String(format!("startup-account-{}", Uuid::new_v4()));
        let result = account::read_account(&handle, request).await;
        let Some(delay) = result.as_ref().err().and_then(retry_delay) else {
            waiting.send_if_modified(std::mem::take);
            return result.map_err(color_eyre::Report::new);
        };
        waiting.send_if_modified(|active| !std::mem::replace(active, true));
        tokio::time::sleep(delay).await;
    }
}

impl StartupDraftPump {
    pub(crate) async fn run_with_workspace_retry<F: Future>(
        &mut self,
        tui: &mut Tui,
        future: F,
    ) -> io::Result<F::Output> {
        let (sender, mut status) = watch::channel(false);
        let future = NETWORK_WAIT.scope(sender, future);
        tokio::pin!(future);
        loop {
            tokio::select! {
                result = self.run_until(tui, &mut future) => {
                    if self.waiting_for_network && result.is_ok() {
                        self.set_network_wait(tui, false)?;
                    }
                    return result;
                }
                Ok(()) = status.changed() => {
                    self.set_network_wait(tui, *status.borrow_and_update())?;
                }
            }
        }
    }

    fn set_network_wait(&mut self, tui: &mut Tui, active: bool) -> io::Result<()> {
        self.waiting_for_network = active;
        if self.initial_screen == StartupDraftInitialScreen::Composer {
            self.refresh_pending_hint();
            return self.redraw_if_visible(tui);
        }
        // Keep the composer hidden during onboarding and session selection.
        tui.draw(u16::from(active), |frame| {
            if active {
                frame.render_widget_ref(&ratatui::text::Line::from(WAITING), frame.area());
            }
        })
    }
}

#[cfg(test)]
mod tests;
