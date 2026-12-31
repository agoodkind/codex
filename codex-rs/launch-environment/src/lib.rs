//! [ag] Merge terminal exports without changing daemon process variables.
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::RwLock;
use std::sync::RwLockReadGuard;
use std::sync::RwLockWriteGuard;

pub mod command_cache;
pub mod shell;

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
static LAUNCH: Mutex<Option<std::io::Result<Variables>>> = Mutex::new(None);
static CURRENT: LazyLock<RwLock<ManagedEnvironment>> = LazyLock::new(RwLock::default);

fn lock_launch() -> MutexGuard<'static, Option<std::io::Result<Variables>>> {
    LAUNCH
        .lock()
        .unwrap_or_else(|err| panic!("launch environment lock: {err:?}"))
}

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

// [ag] Each operation keeps its launch environment until it finishes.
tokio::task_local! {
    static ACTIVE: EnvironmentSnapshot;
}

pub fn snapshot() -> Option<EnvironmentSnapshot> {
    ACTIVE
        .try_with(Clone::clone)
        .ok()
        .or_else(EnvironmentSnapshot::managed_current)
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

pub fn capture_blocking<R>(operation: impl FnOnce() -> R) -> impl FnOnce() -> R {
    let environment = snapshot();
    move || match environment {
        Some(environment) => ACTIVE.sync_scope(environment, operation),
        None => operation(),
    }
}

// Capture before spawning because Tokio does not inherit task-local values.
pub fn scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let environment = snapshot();
    async move {
        match environment {
            Some(environment) => environment.scope(future).await,
            None => future.await,
        }
    }
}

fn exported() -> Variables {
    std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Capture exports before dotenv or temporary PATH changes.
pub fn capture_launch() {
    let mut vars = std::env::vars_os()
        .map(|(key, value)| {
            let invalid = |_| std::io::Error::other("Cannot synchronize non-UTF-8 shell exports");
            Ok((
                key.into_string().map_err(invalid)?,
                value.into_string().map_err(invalid)?,
            ))
        })
        .collect::<std::io::Result<Variables>>();
    if let Ok(exports) = &mut vars {
        scrub(exports);
    }
    *lock_launch() = Some(vars);
}

/// Only a new invocation may publish. A reconnect cannot replay old exports.
pub fn take_launch() -> std::io::Result<Option<Variables>> {
    lock_launch().take().transpose()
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
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        if self.is_managed() {
            ACTIVE.scope(self, future).await
        } else {
            future.await
        }
    }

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
