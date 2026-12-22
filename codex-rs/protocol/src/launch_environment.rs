//! [ag] Replace child environments without changing daemon process variables.
use crate::config_types::ShellEnvironmentPolicy;
use crate::shell_environment;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::RwLock;

type Variables = HashMap<String, String>;
static LAUNCH: Mutex<Option<std::io::Result<Variables>>> = Mutex::new(None);
static CURRENT: RwLock<Option<EnvironmentSnapshot>> = RwLock::new(None);

// [ag] Keep the selected key and headers together across awaits and auth tasks.
tokio::task_local! {
    static PROVIDER_ENVIRONMENT: EnvironmentSnapshot;
}

fn provider_environment() -> Option<EnvironmentSnapshot> {
    PROVIDER_ENVIRONMENT
        .try_with(Clone::clone)
        .ok()
        .or_else(EnvironmentSnapshot::managed_current)
}

pub fn provider_var(name: &str) -> Option<String> {
    match provider_environment() {
        Some(environment) => environment.vars().get(name).cloned(),
        None => std::env::var(name).ok(),
    }
}

// Capture before spawning because Tokio does not inherit task-local values.
pub fn scope_provider_request<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let environment = provider_environment();
    async move {
        match environment {
            Some(environment) => environment.scope_provider(future).await,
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
    *LAUNCH.lock().expect("launch environment lock") = Some(vars);
}

/// Only a new invocation may publish. A reconnect cannot replay old exports.
pub fn take_launch() -> std::io::Result<Option<Variables>> {
    LAUNCH
        .lock()
        .expect("launch environment lock")
        .take()
        .transpose()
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
        !shell_environment::is_non_inheritable_env_var(key)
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
    pub async fn scope_provider<F: Future>(self, future: F) -> F::Output {
        if self.is_managed() {
            PROVIDER_ENVIRONMENT.scope(self, future).await
        } else {
            future.await
        }
    }

    pub fn managed() -> bool {
        CURRENT.read().expect("daemon environment lock").is_some()
    }

    // [ag] A successor may only inherit exports that a managed launch published.
    pub fn managed_current() -> Option<Self> {
        CURRENT.read().expect("daemon environment lock").clone()
    }

    pub fn current() -> Self {
        Self::managed_current().unwrap_or_else(|| Self {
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

    pub fn shell_env(&self, policy: &ShellEnvironmentPolicy, thread: Option<&str>) -> Variables {
        shell_environment::create_env_from_vars(self.vars().clone(), policy, thread)
    }
}

fn replace(current: &mut Option<EnvironmentSnapshot>, vars: Variables) -> u64 {
    let mut next = EnvironmentSnapshot::from_vars(vars);
    if let Some(previous) = current {
        if previous.variables == next.variables {
            return previous.revision;
        }
        next.revision = previous.revision + 1;
    }
    let revision = next.revision;
    *current = Some(next);
    revision
}

pub fn publish(vars: Variables) -> u64 {
    replace(&mut CURRENT.write().expect("daemon environment lock"), vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_new_launch_replaces_exports_only_for_future_turns() {
        let mut current = None;
        let first = Variables::from([
            ("PATH".into(), "/first".into()),
            ("SSL_CERT_FILE".into(), "/old".into()),
        ]);
        assert_eq!(replace(&mut current, first.clone()), 1);
        let active = current.clone().unwrap();
        assert_eq!(replace(&mut current, first), 1);
        assert!(Arc::ptr_eq(
            &active.variables,
            &current.as_ref().unwrap().variables
        ));
        let second = Variables::from([
            ("PATH".into(), "/second".into()),
            ("USER".into(), "local".into()),
            ("NODE_REPL_AUTH_TOKEN".into(), "restricted".into()),
        ]);
        assert_eq!(replace(&mut current, second), 2);
        let next = current.unwrap();
        let policy = ShellEnvironmentPolicy::default();
        let env = next.shell_env(&policy, Some("thread"));
        assert_eq!(env["PATH"], "/second");
        assert_eq!(env["USER"], "local");
        assert_eq!(env["CODEX_THREAD_ID"], "thread");
        assert!(!env.contains_key("SSL_CERT_FILE"));
        assert!(!next.vars().contains_key("NODE_REPL_AUTH_TOKEN"));
        assert_eq!(active.shell_env(&policy, None)["SSL_CERT_FILE"], "/old");
        assert!(!format!("{next:?}").contains("/second"));
    }
}
