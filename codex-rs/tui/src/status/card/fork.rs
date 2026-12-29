//! [ag] Fork additions to `card`.

use super::*;
use crate::status::providers::providers_tab;

impl StatusReport {
    // [ag] Update the open report as each provider finishes its usage request.
    pub(crate) fn set_provider_sections(
        &self,
        sections: Vec<ProviderSection>,
        active_is_third_party: bool,
    ) {
        let mut state = self
            .rate_limit_state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.provider_sections = sections;
        state.active_is_third_party = active_is_third_party;
    }

    // [ag] Show Updates after Session for fork releases and in Linux tests.
    pub(in crate::status) fn show_updates() -> bool {
        crate::uses_fork_updates() || cfg!(all(test, target_os = "linux"))
    }

    pub(crate) fn tab_titles(&self) -> Vec<&'static str> {
        let mut titles = vec!["Overview", "Configuration", "Session"];
        if Self::show_updates() {
            titles.push("Updates");
        }
        if !self
            .rate_limit_state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .provider_sections
            .is_empty()
        {
            titles.push("Providers");
        }
        titles
    }

    pub(in crate::status) fn providers(&self, width: u16) -> Option<StatusTab> {
        let state = self
            .rate_limit_state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (!state.provider_sections.is_empty())
            .then(|| providers_tab(&state.provider_sections, width))
    }

    // [ag] Follow a handoff while the status panel stays open.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub(crate) fn watch_versions(
        self: &std::sync::Arc<Self>,
        home: PathBuf,
        sender: crate::app_event_sender::AppEventSender,
        key: Option<crate::backend_id::ThreadKey>,
    ) {
        let report = std::sync::Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                let Some(report) = report.upgrade() else {
                    break;
                };
                let mut connection = report.remote_connection.clone();
                if let (Some(conn), Some(server)) = (
                    &mut connection,
                    key.and_then(|key| sender.thread_server(key)),
                ) {
                    conn.version = Some(format!("v{}", server.version));
                }
                let path = home.clone();
                let Ok(next) = tokio::task::spawn_blocking(move || {
                    crate::status::updates::Versions::read(&path, connection)
                })
                .await
                else {
                    break;
                };
                let mut versions = report
                    .versions
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if *versions != next {
                    *versions = next;
                    sender.send(crate::app_event::AppEvent::ForkStatusChanged);
                }
            }
        });
    }

    pub(in crate::status) fn updates(&self, width: u16) -> Option<StatusTab> {
        if width == 0 {
            return Self::show_updates().then(StatusTab::default);
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if Self::show_updates() {
            let status = crate::fork_update::banner();
            let status = status
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return Some(crate::status::updates::tab(
                width,
                &status,
                &self
                    .versions
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                codex_build_info::runtime_version(),
            ));
        }
        None
    }
}
