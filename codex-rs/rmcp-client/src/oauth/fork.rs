//! [ag] Fork additions to `oauth`.

use super::*;
use codex_credential_policy::Mode;

impl EnabledStoreMode {
    pub(super) fn policy(self) -> Mode {
        match self {
            Self::Auto => Mode::Auto,
            Self::File => Mode::File,
            Self::Keyring => Mode::Keyring,
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) const FORK_KEYRING_SERVICE: &str = "agoodkind-codex MCP Credentials";

// [ag] A refresh must update the same installation that supplied the login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyringOwner {
    Local,
    #[cfg(target_os = "macos")]
    OpenAi,
}

#[cfg(target_os = "macos")]
pub(crate) fn interaction_required(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .and_then(|source| source.downcast_ref::<codex_keyring_store::CredentialStoreError>())
            .is_some_and(codex_keyring_store::is_interaction_required)
    })
}

impl KeyringOwner {
    pub(crate) fn service(self) -> &'static str {
        #[cfg(target_os = "macos")]
        if self == Self::Local {
            return FORK_KEYRING_SERVICE;
        }
        KEYRING_SERVICE
    }

    pub(crate) fn namespace(self) -> LocalSecretsNamespace {
        #[cfg(target_os = "macos")]
        if self == Self::Local {
            return LocalSecretsNamespace::ForkMcpOAuth;
        }
        LocalSecretsNamespace::McpOAuth
    }
}
