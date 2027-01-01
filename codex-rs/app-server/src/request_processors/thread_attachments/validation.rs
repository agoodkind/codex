use super::*;

pub(super) fn validate_attachment_identity(
    attachment_type: &str,
    identity_key: &str,
) -> Result<(), JSONRPCErrorError> {
    if attachment_type.trim().is_empty() {
        return Err(invalid_params("attachmentType must not be empty"));
    }
    if attachment_type.len() > MAX_THREAD_ATTACHMENT_TYPE_BYTES {
        return Err(invalid_params(format!(
            "attachmentType must not exceed {MAX_THREAD_ATTACHMENT_TYPE_BYTES} bytes"
        )));
    }
    if identity_key.trim().is_empty() {
        return Err(invalid_params("identityKey must not be empty"));
    }
    if identity_key.len() > MAX_THREAD_ATTACHMENT_IDENTITY_KEY_BYTES {
        return Err(invalid_params(format!(
            "identityKey must not exceed {MAX_THREAD_ATTACHMENT_IDENTITY_KEY_BYTES} bytes"
        )));
    }
    Ok(())
}
