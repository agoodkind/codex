//! [ag] Decide when the terminal may resume a saved chat and build OSC 7577 reports.
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codex_protocol::ThreadId;
use codex_utils_absolute_path::AbsolutePathBuf;
use codex_utils_path_uri::PathUri;
use sha2::Digest as _;
use sha2::Sha256;
use std::path::Path;
use std::path::PathBuf;

mod installation;
pub use installation::Installation;
pub use installation::MANAGED_CLI_FROM_HOME;
pub use installation::confirmed_workspace;

// Stay within the minimum full sequence size supported by OSC 7577 terminals.
pub const MAX_REPORT_BYTES: usize = 2048;
const FRAMING_BYTES: usize = "\x1b]7577;:mac=\x1b\\".len() + 64;

#[derive(Clone, derive_more::Debug)]
#[debug("Launch([redacted])")]
pub struct Launch {
    token: String,
    executable: AbsolutePathBuf,
    user_home: Option<PathBuf>,
    no_daemon: bool,
}

impl Launch {
    pub fn new(
        token: String,
        executable: &AbsolutePathBuf,
        no_daemon: bool,
        user_home: Option<PathBuf>,
    ) -> Option<Self> {
        if !cfg!(unix)
            || executable.as_path().to_str()?.contains(char::is_control)
            || !(22..=64).contains(&token.len())
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        Some(Self {
            token,
            executable: executable.clone(),
            user_home,
            no_daemon,
        })
    }
}

pub enum Probe {
    Keep,
    Cancel,
    Check(PathBuf),
}

pub struct Registration {
    launch: Launch,
    path: Option<PathBuf>,
    watching: bool,
    eligible: bool,
    reported: Option<(ThreadId, PathUri)>,
    invalidated: bool,
}

impl Registration {
    pub fn new(launch: Launch) -> Self {
        Self {
            launch,
            path: None,
            watching: false,
            eligible: false,
            reported: None,
            invalidated: false,
        }
    }

    /// Only the private restart socket may transfer the pane credential.
    pub fn restart_token(&self) -> String {
        self.launch.token.clone()
    }

    pub fn executable(&self) -> &Path {
        self.launch.executable.as_path()
    }

    pub fn user_home(&self) -> Option<&Path> {
        self.launch.user_home.as_deref()
    }

    // A running turn may still write to a root the user removed for the next turn.
    pub fn accepts(&self, parent: ThreadId, running: bool, grants_changed: bool) -> bool {
        !running || (!grants_changed && self.reported.as_ref().is_some_and(|(id, _)| *id == parent))
    }

    pub fn invalidate(&mut self) {
        self.invalidated = true;
        self.path = None;
        self.eligible = false;
    }

    pub fn probe(&mut self, path: Option<&Path>, has_activity: bool) -> Probe {
        if path == self.path.as_deref() && (self.eligible || self.watching || !has_activity) {
            return Probe::Keep;
        }
        self.path = path.map(Path::to_owned);
        self.watching = has_activity;
        self.eligible = false;
        self.path.clone().map_or(Probe::Cancel, Probe::Check)
    }

    pub fn checked(&mut self, eligible: bool) {
        self.eligible = eligible;
    }

    pub fn eligible(&self) -> bool {
        self.eligible
    }

    pub fn report(
        &self,
        target: Option<(ThreadId, &PathUri)>,
        time: i64,
        pid: u32,
    ) -> Option<String> {
        let reported = self.reported.as_ref().map(|(target, cwd)| (*target, cwd));
        if reported == target && (!self.invalidated || target.is_none()) {
            return None;
        }
        if time <= 0 {
            return None;
        }
        let mut body = format!("pid={pid}:time={time}:");
        if let Some((thread_id, cwd)) = target {
            // Let resume choose its backend again unless the launch disabled the daemon.
            let id = thread_id.to_string();
            body.push_str("argv=");
            // [ag] The terminal can match the program name against its resume rules.
            STANDARD.encode_string("codex", &mut body);
            let flag = self.launch.no_daemon.then_some("--no-daemon");
            for arg in ["resume", &id].into_iter().chain(flag) {
                body.push(',');
                STANDARD.encode_string(arg, &mut body);
            }
            // The UUID is sufficient to resume. Omit the optional directory if
            // it cannot be represented or would make the terminal drop the report.
            if let Ok(path) = cwd.to_abs_path()
                && let Some(path) = path.as_path().to_str()
                && !path.contains(char::is_control)
            {
                let encoded = STANDARD.encode(path);
                if FRAMING_BYTES + body.len() + ":cwd=".len() + encoded.len() <= MAX_REPORT_BYTES {
                    body.push_str(":cwd=");
                    body.push_str(&encoded);
                }
            }
        } else {
            body.push_str("clear=1");
        }
        // Send the digest with the body. Keep the token private.
        let mac = Sha256::new_with_prefix(&body)
            .chain_update(b":")
            .chain_update(&self.launch.token)
            .finalize();
        let report = format!("\x1b]7577;{body}:mac={mac:x}\x1b\\");

        (report.len() <= MAX_REPORT_BYTES).then_some(report)
    }

    /// Record the report only after the terminal accepts every byte.
    pub fn published(&mut self, target: Option<(ThreadId, &PathUri)>) {
        self.reported = target.map(|(target, cwd)| (target, cwd.clone()));
        self.invalidated = false;
    }
}

#[cfg(test)]
mod tests;
