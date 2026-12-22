//! [ag] Apply the shell policy to the environment selected for this operation.
use crate::config_types::ShellEnvironmentPolicy;
use crate::shell_environment;
pub use codex_launch_environment::*;
use std::collections::HashMap;

pub trait ShellEnvironment {
    fn shell_env(
        &self,
        policy: &ShellEnvironmentPolicy,
        thread: Option<&str>,
    ) -> HashMap<String, String>;
}

impl ShellEnvironment for EnvironmentSnapshot {
    fn shell_env(
        &self,
        policy: &ShellEnvironmentPolicy,
        thread: Option<&str>,
    ) -> HashMap<String, String> {
        shell_environment::create_env_from_vars(self.vars().clone(), policy, thread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_new_launch_replaces_exports_only_for_future_turns() {
        let first = EnvironmentSnapshot::from_vars(HashMap::from([(
            "SSL_CERT_FILE".into(),
            "/old".into(),
        )]));
        let next = EnvironmentSnapshot::from_vars(HashMap::from([
            ("PATH".into(), "/second".into()),
            ("NODE_REPL_AUTH_TOKEN".into(), "restricted".into()),
        ]));
        let policy = ShellEnvironmentPolicy::default();
        let env = next.shell_env(&policy, Some("thread"));
        assert_eq!(env["PATH"], "/second");
        assert_eq!(env["CODEX_THREAD_ID"], "thread");
        assert!(!env.contains_key("SSL_CERT_FILE"));
        assert!(!next.vars().contains_key("NODE_REPL_AUTH_TOKEN"));
        assert_eq!(first.shell_env(&policy, None)["SSL_CERT_FILE"], "/old");
    }
}
