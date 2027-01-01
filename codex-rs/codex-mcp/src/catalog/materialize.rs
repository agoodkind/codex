use super::McpServerRegistration;
use super::McpServerSource;
use super::RegistrationPrecedence;
use super::ResolvedMcpServer;
use codex_config::McpServerConfig;
use std::cmp::Reverse;

impl ResolvedMcpServer {
    pub(super) fn materialize(&self, config: McpServerConfig) -> McpServerRegistration {
        let source = self.source.clone();
        let precedence = match &source {
            McpServerSource::Plugin(_) => RegistrationPrecedence::Plugin(Reverse(0)),
            McpServerSource::SelectedPlugin(_) => {
                RegistrationPrecedence::SelectedPlugin(Reverse(0))
            }
            McpServerSource::Config => RegistrationPrecedence::Config,
            McpServerSource::Compatibility { .. } => RegistrationPrecedence::Compatibility,
            McpServerSource::Extension { .. } => RegistrationPrecedence::Extension(0),
        };
        let credential_policy = self.credential_policy();
        let mut registration = McpServerRegistration::new(
            self.name().to_owned(),
            source,
            config,
            precedence,
            credential_policy,
        );
        if self.key.scoped_environment_id().is_some() {
            registration = registration.with_environment_scope();
        }
        registration.protocol_mode = self.protocol_mode();
        if self.request_auth_provider().is_some()
            || self.request_hook().is_some()
            || self.in_process_transport().is_some()
        {
            // A materialized registration cannot retarget in-process credentials.
            if registration.config.transport != self.config().transport {
                registration.config.enabled = false;
            } else {
                registration.request_auth_provider = self.request_auth_provider().cloned();
                registration.request_hook = self.request_hook().cloned();
                registration.in_process_transport = self.in_process_transport().cloned();
            }
        }
        registration
    }
}

#[cfg(test)]
mod tests;
