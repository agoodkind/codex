//! [ag] Register saved local chats with OSC 7577. Check the running executable
//! before reporting the command by name for the terminal's resume rules.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::thread_events::ThreadEventAttachment;
use crate::reactive::Task;
use crate::session_state::ConfirmedPermissions;
use crate::session_state::ThreadSessionState;
use codex_protocol::ThreadId;
use codex_protocol::models::PermissionProfile;
use codex_terminal_resume::Installation;
pub(crate) use codex_terminal_resume::Launch;
use codex_terminal_resume::Probe;
use codex_terminal_resume::Registration;
use codex_utils_path_uri::PathUri;

impl crate::Cli {
    /// Use the same canonical executable the CLI retained for daemon management.
    pub fn configure_terminal_resume(&mut self, token: Option<String>) {
        self.terminal_resume = token
            .filter(|_| crate::terminal_capabilities::can_report_program_resume())
            .and_then(|token| {
                Launch::new(
                    token,
                    self.daemon_cli_executable.as_ref()?,
                    self.no_daemon,
                    dirs::home_dir(),
                )
            });
    }
}

/// A restored shell may lose a command-local CODEX_HOME assignment. The default
/// directory can itself be a symlink, while explicit overrides are canonicalized.
pub(crate) fn uses_default_home(codex_home: &Path, user_home: &Path) -> bool {
    let default = user_home.join(".codex");
    default == codex_home || dunce::canonicalize(default).is_ok_and(|path| path == codex_home)
}

// An embedded client can have a richer profile than the server's projection.
// A pending edit can also differ from the permissions still in force.
#[derive(Clone, PartialEq)]
struct WriteAccess {
    server: Arc<ConfirmedPermissions>,
    local: Option<PermissionProfile>,
}

impl WriteAccess {
    fn for_session(session: &ThreadSessionState) -> Option<Self> {
        let server = session.confirmed_permissions.as_ref()?;
        codex_terminal_resume::confirmed_workspace(
            session.thread_settings_confirmed,
            &session.cwd,
            &server.cwd,
            &session.runtime_workspace_roots,
            &server.roots,
        )
        .then(|| Self {
            server: Arc::clone(server),
            local: (session.permission_profile != server.profile)
                .then(|| session.permission_profile.clone()),
        })
    }

    // Check the current installation. The terminal resolves the command on restart.
    fn allows_installation(&self, exe: &Path, user_home: Option<&Path>) -> Option<()> {
        let cwd = std::fs::canonicalize(self.server.cwd.to_abs_path().ok()?).ok()?;
        let project = codex_git_utils::get_git_repo_root(&cwd);
        let home = user_home.and_then(|home| std::fs::canonicalize(home).ok());
        let policy = Installation::check(exe, &cwd, project.as_deref(), home.as_deref())?;
        for root in &self.server.roots {
            // Optional workspace directories may not exist yet.
            let root = root.to_abs_path().ok()?;
            let canonical_root = root
                .as_path()
                .try_exists()
                .ok()?
                .then(|| root.canonicalize());
            let canonical_root = canonical_root.transpose().ok()?;
            policy.check_root(root.as_path(), canonical_root.as_deref())?;
        }
        policy.check_permissions(&self.server.profile, self.local.as_ref())
    }
}

pub(crate) struct Reporter {
    registration: Registration,
    grants: Vec<WriteAccess>,
    probe: Option<Task<bool>>,
}

impl Reporter {
    pub(crate) fn new(launch: Launch) -> Box<Self> {
        Box::new(Self {
            registration: Registration::new(launch),
            grants: Vec::new(),
            probe: None,
        })
    }

    pub(super) fn restart_token(&self) -> String {
        self.registration.restart_token()
    }

    pub(crate) fn invalidate(&mut self) {
        self.registration.invalidate();
        self.probe = None;
    }

    pub(super) async fn update_from_app(&mut self, app: &super::App, writer: &mut impl Write) {
        let mut grants = Vec::new();
        let candidate = app.terminal_resume_candidate().await;
        let parent = candidate.and_then(|(parent, mut running)| {
            grants.push(WriteAccess::for_session(&parent)?);
            // A side chat can have wider write access than its parent.
            for id in app.threads.side_threads.keys() {
                let channel = app.threads.thread_event_channels.get(id)?;
                if channel.attachment() != ThreadEventAttachment::Live {
                    return None;
                }
                let store = channel.store.try_lock().ok()?;
                running |= store.active_turn_id().is_some();
                grants.push(WriteAccess::for_session(store.session.as_ref()?)?);
            }
            self.registration
                .accepts(parent.thread_id, running, self.grants != grants)
                .then_some(parent)
        });
        if self.grants != grants {
            self.grants = grants;
            self.invalidate();
        }
        self.update(
            parent.as_deref(),
            app.chat_widget.has_persistable_activity(),
            writer,
        );
    }

    fn update(
        &mut self,
        session: Option<&ThreadSessionState>,
        has_activity: bool,
        writer: &mut impl Write,
    ) {
        let path = session.and_then(|s| s.rollout_path.as_deref());
        match self.registration.probe(path, has_activity) {
            Probe::Keep => {}
            Probe::Cancel => self.probe = None,
            Probe::Check(path) => {
                let executable = self.registration.executable().to_owned();
                let user_home = self.registration.user_home().map(Path::to_owned);
                let grants = self.grants.clone();
                self.probe = Some(Task::spawn(async move {
                    // A blank composer needs just one check. Once the first
                    // turn or rename arrives the writer may still be flushing.
                    let mut delay = Duration::from_millis(100);
                    loop {
                        if tokio::fs::metadata(&path)
                            .await
                            .is_ok_and(crate::app::is_saved_rollout)
                        {
                            return tokio::task::spawn_blocking(move || {
                                grants.iter().all(|grant| {
                                    grant
                                        .allows_installation(
                                            executable.as_path(),
                                            user_home.as_deref(),
                                        )
                                        .is_some()
                                })
                            })
                            .await
                            .unwrap_or(false);
                        }
                        if !has_activity {
                            return false;
                        }
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(Duration::from_secs(30));
                    }
                }));
            }
        }
        let desired = session
            .filter(|_| self.registration.eligible())
            .map(|s| (s.thread_id, &s.cwd));
        self.publish(desired, writer);
    }

    pub(super) async fn check_save(&mut self) -> Option<()> {
        self.registration
            .checked(Task::take(&mut self.probe).await?);
        Some(())
    }

    pub(crate) fn clear(&mut self, writer: &mut impl Write) {
        self.publish(/*target*/ None, writer);
    }

    fn publish(&mut self, target: Option<(ThreadId, &PathUri)>, writer: &mut impl Write) {
        if let Some(report) =
            self.registration
                .report(target, chrono::Utc::now().timestamp(), std::process::id())
            && writer.write_all(report.as_bytes()).is_ok()
            && writer.flush().is_ok()
        {
            self.registration.published(target);
        }
    }
}

#[cfg(test)]
#[path = "terminal_resume_tests.rs"]
mod tests;
