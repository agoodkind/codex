use super::*;

pub(super) fn child_env(params: &ExecParams) -> HashMap<String, String> {
    let mut env = match &params.env_policy {
        Some(env_policy) => {
            let policy = shell_environment_policy(env_policy);
            let mut env = shell_environment::create_env(&policy, /*thread_id*/ None);
            env.extend(params.env.clone());
            env
        }
        None => params.env.clone(),
    };
    env.remove(crate::CODEX_EXEC_SERVER_EXIT_ON_STDIN_CLOSE_ENV_VAR);
    env.retain(|name, _| !shell_environment::is_non_inheritable_env_var(name));
    apply_exec_metadata(&mut env, params.metadata.as_ref());
    env
}

pub(crate) fn apply_exec_metadata(
    env: &mut HashMap<String, String>,
    metadata: Option<&crate::protocol::ExecMetadata>,
) {
    if let Some(metadata) = metadata {
        #[cfg(windows)]
        env.retain(|name, _| !name.eq_ignore_ascii_case(CODEX_THREAD_ID_ENV_VAR));
        match metadata.thread_id {
            Some(thread_id) => {
                env.insert(CODEX_THREAD_ID_ENV_VAR.to_string(), thread_id.to_string());
            }
            None => {
                env.remove(CODEX_THREAD_ID_ENV_VAR);
            }
        }
    }
    shell_environment::set_tool_call_id_env_var(
        env,
        metadata.and_then(|metadata| metadata.tool_call_id.as_deref()),
    );
}

pub(crate) fn shell_environment_policy(env_policy: &ExecEnvPolicy) -> ShellEnvironmentPolicy {
    ShellEnvironmentPolicy {
        inherit: env_policy.inherit.clone(),
        ignore_default_excludes: env_policy.ignore_default_excludes,
        exclude: env_policy
            .exclude
            .iter()
            .map(|pattern| EnvironmentVariablePattern::new_case_insensitive(pattern))
            .collect(),
        r#set: env_policy.r#set.clone(),
        include_only: env_policy
            .include_only
            .iter()
            .map(|pattern| EnvironmentVariablePattern::new_case_insensitive(pattern))
            .collect(),
        use_profile: false,
    }
}
