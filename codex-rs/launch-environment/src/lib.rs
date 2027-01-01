//! [ag] Merge terminal exports without changing daemon process variables.
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;
use std::sync::RwLockReadGuard;
use std::sync::RwLockWriteGuard;

mod capture; // [ag]
pub mod command_cache;
pub mod shell;
mod task; // [ag]

pub use capture::capture_launch;
use capture::exported;
pub use capture::take_launch;
pub use task::capture_blocking;
pub use task::scope;
pub use task::snapshot;

pub const CODEX_EXEC_SERVER_NOISE_AUTH_TOKEN_ENV_VAR: &str = "CODEX_EXEC_SERVER_NOISE_AUTH_TOKEN";
pub const OPENAI_FEDERATION_RULE_ID_ENV_VAR: &str = "OPENAI_FEDERATION_RULE_ID";
pub const OPENAI_IDENTITY_TOKEN_FILE_ENV_VAR: &str = "OPENAI_IDENTITY_TOKEN_FILE";
pub const OPENAI_IDENTITY_TOKEN_SOURCE_ENV_VAR: &str = "OPENAI_IDENTITY_TOKEN_SOURCE";
pub const OPENAI_SPIFFE_AUDIENCE_ENV_VAR: &str = "OPENAI_SPIFFE_AUDIENCE";
pub const OPENAI_SPIFFE_ID_ENV_VAR: &str = "OPENAI_SPIFFE_ID";
pub const SPIFFE_ENDPOINT_SOCKET_ENV_VAR: &str = "SPIFFE_ENDPOINT_SOCKET";
pub const OPENAI_WORKLOAD_IDENTITY_CONTEXT_ENV_VAR: &str = "OPENAI_WORKLOAD_IDENTITY_CONTEXT";

/// Environment variables that model-reachable child processes must not inherit.
pub const NON_INHERITABLE_ENV_VARS: &[&str] = &[
    CODEX_EXEC_SERVER_NOISE_AUTH_TOKEN_ENV_VAR,
    "NODE_REPL_AUTH_TOKEN",
    "CODEX_GUARDIAN_DECISIONS_API_KEY",
    OPENAI_FEDERATION_RULE_ID_ENV_VAR,
    OPENAI_IDENTITY_TOKEN_FILE_ENV_VAR,
    OPENAI_IDENTITY_TOKEN_SOURCE_ENV_VAR,
    OPENAI_SPIFFE_AUDIENCE_ENV_VAR,
    OPENAI_SPIFFE_ID_ENV_VAR,
    OPENAI_WORKLOAD_IDENTITY_CONTEXT_ENV_VAR,
];

pub fn is_non_inheritable_env_var(name: &str) -> bool {
    NON_INHERITABLE_ENV_VARS
        .iter()
        .any(|restricted| restricted.eq_ignore_ascii_case(name))
}

type Variables = HashMap<String, String>;
static CURRENT: LazyLock<RwLock<ManagedEnvironment>> = LazyLock::new(RwLock::default);

fn read_environment() -> RwLockReadGuard<'static, ManagedEnvironment> {
    CURRENT
        .read()
        .unwrap_or_else(|err| panic!("daemon environment lock: {err:?}"))
}

fn write_environment() -> RwLockWriteGuard<'static, ManagedEnvironment> {
    CURRENT
        .write()
        .unwrap_or_else(|err| panic!("daemon environment lock: {err:?}"))
}

pub fn var(name: &str) -> Result<String, std::env::VarError> {
    match snapshot() {
        Some(environment) => environment
            .vars()
            .get(name)
            .cloned()
            .ok_or(std::env::VarError::NotPresent),
        None => std::env::var(name),
    }
}

pub fn var_os(name: &str) -> Option<OsString> {
    match snapshot() {
        Some(environment) => environment.vars().get(name).map(OsString::from),
        None => std::env::var_os(name),
    }
}

/// Apply the snapshot before adding command-specific overrides.
pub fn apply(command: &mut std::process::Command) {
    if let Some(environment) = snapshot() {
        command.env_clear().envs(environment.vars());
    }
}

#[derive(Clone)]
pub struct EnvironmentSnapshot {
    revision: u64,
    variables: Arc<Variables>,
}

impl fmt::Debug for EnvironmentSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvironmentSnapshot")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl Default for EnvironmentSnapshot {
    fn default() -> Self {
        Self::current()
    }
}

fn scrub(vars: &mut Variables) {
    vars.retain(|key, _| {
        !is_non_inheritable_env_var(key)
            && !matches!(
                key.as_str(),
                "CODEX_THREAD_ID"
                    | "CODEX_SESSION_ID"
                    | "CODEX_TOOL_CALL_ID"
                    | "CODEX_PERMISSION_PROFILE"
                    | "CODEX_VERSION"
            )
    });
}

impl EnvironmentSnapshot {
    pub fn managed() -> bool {
        read_environment().current.is_some()
    }

    // [ag] A successor may only inherit exports that a managed launch published.
    pub fn managed_current() -> Option<Self> {
        read_environment().current.clone()
    }

    pub fn current() -> Self {
        snapshot().unwrap_or_else(|| Self {
            revision: 0,
            variables: Arc::new(exported()),
        })
    }

    pub fn from_vars(mut vars: Variables) -> Self {
        scrub(&mut vars);
        Self {
            revision: 1,
            variables: Arc::new(vars),
        }
    }

    pub fn vars(&self) -> &Variables {
        &self.variables
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_managed(&self) -> bool {
        self.revision != 0
    }

    pub fn downgrade(&self) -> std::sync::Weak<Variables> {
        Arc::downgrade(&self.variables)
    }
}

#[derive(Default)]
struct ManagedEnvironment {
    current: Option<EnvironmentSnapshot>,
    credentials: HashSet<String>,
}

impl ManagedEnvironment {
    fn merge(&mut self, mut vars: Variables) -> u64 {
        scrub(&mut vars);
        let Some(previous) = &self.current else {
            self.current = Some(EnvironmentSnapshot::from_vars(vars));
            return 1;
        };
        vars.retain(|name, value| {
            let old = previous.vars().get(name);
            old != Some(value)
                && !(value.trim().is_empty()
                    && self.credentials.contains(name)
                    && old.is_some_and(|old| !old.trim().is_empty()))
        });
        if vars.is_empty() {
            return previous.revision;
        }

        // Active turns keep their snapshot, including its cache identity.
        let mut merged = previous.vars().clone();
        merged.extend(vars);
        let revision = previous.revision + 1;
        self.current = Some(EnvironmentSnapshot {
            revision,
            variables: Arc::new(merged),
        });
        revision
    }
}

/// Protect credentials used by any loaded provider until the daemon exits.
pub fn protect_credentials<'a>(names: impl Iterator<Item = &'a str>) {
    let mut state = write_environment();
    if state.current.is_some() {
        state.credentials.extend(names.map(str::to_owned));
    }
}

/// Merge a verified terminal launch into the shared environment for future operations.
pub fn publish(vars: Variables) -> u64 {
    write_environment().merge(vars)
}

#[cfg(test)]
mod tests;
