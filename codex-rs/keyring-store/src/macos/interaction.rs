use super::*;

pub(super) fn platform_error(error: SecurityError) -> CredentialStoreError {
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

pub(super) fn without_dialogs<T>(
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
