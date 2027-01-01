use super::*;

pub(super) async fn verified_executable(executable: &Path, identifier: &str) -> Result<PathBuf> {
    let path = tokio::fs::canonicalize(executable)
        .await
        .with_context(|| format!("Install OpenAI's executable at {}", executable.display()))?;
    let requirement = format!(
        r#"-R=anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "2DC432GLL2" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#
    );
    let verified = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", &requirement])
        .arg(&path)
        .kill_on_drop(true)
        .status()
        .await
        .context("Cannot verify the OpenAI signature")?;
    ensure!(
        verified.success(),
        "Install OpenAI's signed {identifier} at {}",
        executable.display()
    );
    Ok(path)
}
