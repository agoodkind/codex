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

fn platform_error(error: SecurityError) -> CredentialStoreError {
    CredentialStoreError::new(keyring::Error::PlatformFailure(Box::new(error)))
}

/// Detect native authorization errors without inspecting localized messages.
pub fn is_interaction_required(error: &CredentialStoreError) -> bool {
    const USER_CANCELED: i32 = -128;
    const AUTH_FAILED: i32 = -25293;
    const INTERACTION_NOT_ALLOWED: i32 = -25308;
    const INTERACTION_REQUIRED: i32 = -25315;

    let mut source = error.source();
    while let Some(cause) = source {
        if let Some(native) = cause.downcast_ref::<SecurityError>() {
            return matches!(
                native.code(),
                USER_CANCELED | AUTH_FAILED | INTERACTION_NOT_ALLOWED | INTERACTION_REQUIRED
            );
        }
        source = cause.source();
    }
    false
}

fn without_dialogs<T>(
    operation: impl FnOnce() -> Result<T, CredentialStoreError>,
) -> Result<T, CredentialStoreError> {
    let _guard = lock();
    // The Security framework guard always enables interaction on drop.
    let _restore = if SecKeychain::user_interaction_allowed().map_err(platform_error)? {
        Some(SecKeychain::disable_user_interaction().map_err(platform_error)?)
    } else {
        None
    };
    operation()
}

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
