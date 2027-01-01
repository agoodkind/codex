use super::*;

pub(super) fn validate_thread_section_appearance(
    appearance: &ThreadSectionAppearance,
) -> Result<(), JSONRPCErrorError> {
    for (field, value) in [
        ("icon", appearance.icon.as_ref()),
        ("color", appearance.color.as_ref()),
    ] {
        if value.is_some_and(|value| value.len() > MAX_THREAD_SECTION_APPEARANCE_FIELD_BYTES) {
            return Err(invalid_params(format!(
                "section appearance {field} must not exceed {MAX_THREAD_SECTION_APPEARANCE_FIELD_BYTES} bytes"
            )));
        }
    }
    Ok(())
}
