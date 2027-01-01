use codex_app_server_protocol::CodexErrorInfo;

/// Only a later turn supersedes a misalignment precaution.
pub(super) fn obsolete(latest: &str, turn: &str, error: Option<&CodexErrorInfo>) -> bool {
    turn != latest && matches!(error, Some(CodexErrorInfo::MisalignmentPolicyViolation))
}

#[cfg(test)]
mod tests;
