//! [ag] Verify the final Windows archive on a Linux release runner.
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs::File;
use std::io;
use std::path::Path;

fn main() -> Result<()> {
    let target = std::env::var("TARGET")?;
    let version = std::env::var("CODEX_RELEASE_VERSION")?;
    let path = std::env::args_os()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("Supply a Windows ZIP path"))?;
    verify(Path::new(&path), &target, &version)
}

fn verify(path: &Path, target: &str, version: &str) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(path)?)?;
    let metadata: serde_json::Value = serde_json::from_reader(zip.by_name("codex-package.json")?)?;
    ensure!(
        metadata["target"] == target
            && metadata["version"] == version
            && metadata["entrypoint"] == "bin/codex.exe",
        "Invalid Windows package metadata"
    );
    for name in [
        "bin/codex-exec-server.exe",
        "bin/codex-code-mode-host.exe",
        "codex-path/rg.exe",
        "codex-resources/codex-command-runner.exe",
        "codex-resources/codex-windows-sandbox-setup.exe",
        "codex-resources/voice/bin/codex-voice-host.exe",
        "codex-resources/voice/manifest.json",
    ] {
        let mut entry = zip
            .by_name(name)
            .with_context(|| format!("Missing {name}"))?;
        ensure!(
            entry.is_file() && io::copy(&mut entry, &mut io::sink())? > 0,
            "Invalid {name}"
        );
    }
    let temp = tempfile::tempdir()?;
    let cli = temp.path().join("codex.exe");
    io::copy(
        &mut zip.by_name("bin/codex.exe")?,
        &mut File::create_new(&cli)?,
    )?;
    ensure!(
        codex_daemon_updates::executable_version(&cli, target)? == version,
        "Expected CLI version {version}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn ag_rejects_windows_package_without_executor() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("package.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        zip.start_file("codex-package.json", SimpleFileOptions::default())?;
        zip.write_all(br#"{"entrypoint":"bin/codex.exe","version":"1.0.0+ag.1","target":"aarch64-pc-windows-msvc"}"#)?;
        zip.finish()?;
        let failure = verify(&path, "aarch64-pc-windows-msvc", "1.0.0+ag.1").unwrap_err();
        assert!(failure.to_string().contains("bin/codex-exec-server.exe"));
        Ok(())
    }
}
