//! [ag] Serialize access to the process-wide Keychain interaction setting.

use crate::CredentialStoreError;
use crate::KeyringStore;
use crate::PlatformStore;
use security_framework::base::Error as SecurityError;
use security_framework::os::macos::keychain::SecKeychain;
use std::error::Error;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

pub(super) fn lock() -> MutexGuard<'static, ()> {
    static INTERACTION: Mutex<()> = Mutex::new(());
    INTERACTION.lock().unwrap_or_else(PoisonError::into_inner)
}

mod interaction; // [ag]
pub use interaction::is_interaction_required;
#[cfg(test)]
use interaction::platform_error;
use interaction::without_dialogs;

/// Read and update credentials only when macOS can proceed without user input.
#[derive(Debug, Clone, Copy)]
pub struct SilentKeyringStore;

impl KeyringStore for SilentKeyringStore {
    fn load(&self, service: &str, account: &str) -> Result<Option<String>, CredentialStoreError> {
        without_dialogs(|| PlatformStore.load(service, account))
    }

    fn save(&self, service: &str, account: &str, value: &str) -> Result<(), CredentialStoreError> {
        without_dialogs(|| PlatformStore.save(service, account, value))
    }

    fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialStoreError> {
        without_dialogs(|| PlatformStore.delete(service, account))
    }
}

#[cfg(test)]
#[path = "macos_tests.rs"]
mod tests;
