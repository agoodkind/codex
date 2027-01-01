#[cfg(target_os = "macos")]
use super::Signer;
#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
#[cfg(target_os = "macos")]
use std::path::Path;

// [ag] A file can fail to meet its signing requirement if macOS has not
// cached its notarization ticket.
#[cfg(any(target_os = "macos", test))]
fn verify_with_ticket(
    mut meets_requirement: impl FnMut() -> Result<bool>,
    lookup: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !meets_requirement()? {
        lookup()?;
        ensure!(
            meets_requirement()?,
            "macOS rejected the signing requirement after the notarization check"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_notarization(path: &Path) -> Result<()> {
    let output = std::process::Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--strict",
            "--all-architectures",
            "--check-notarization",
        ])
        .arg(path)
        .output()
        .context("Cannot run /usr/bin/codesign")?;
    ensure!(
        output.status.success(),
        "codesign could not verify notarization ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn verify(path: &Path, signer: Signer) -> Result<()> {
    use core_foundation::url::CFURL;
    use security_framework::os::macos::code_signing::Flags;
    use security_framework::os::macos::code_signing::SecRequirement;
    use security_framework::os::macos::code_signing::SecStaticCode;

    let url = CFURL::from_path(path, false).context("Invalid code path")?;
    let requirement = signer
        .requirement(option_env!("CODEX_FORK_TEAM_ID"))?
        .parse::<SecRequirement>()?;
    let flags = Flags::STRICT_VALIDATE | Flags::CHECK_ALL_ARCHITECTURES;
    verify_with_ticket(
        || {
            // Apple's CSCommon.h defines errSecCSReqFailed.
            const ERR_SEC_CS_REQ_FAILED: i32 = -67050;
            let code = SecStaticCode::from_path(&url, Flags::NONE)?;
            match code.check_validity(flags, &requirement) {
                Ok(()) => Ok(true),
                Err(error) if error.code() == ERR_SEC_CS_REQ_FAILED => Ok(false),
                Err(error) => Err(error.into()),
            }
        },
        || check_notarization(path),
    )
    .with_context(|| {
        format!(
            "Signature or notarization check failed for {}",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests;
