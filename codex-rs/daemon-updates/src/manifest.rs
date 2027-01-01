use super::*;

#[derive(Deserialize)]
#[serde(try_from = "PublishedManifest")]
pub struct Manifest {
    pub upstream: String,
    pub revision: u64,
    pub sha256: String,
    pub tag: String,
}

// [ag] Older Apple clients read the top-level checksum.
#[derive(Deserialize)]
struct PublishedManifest {
    upstream: String,
    revision: u64,
    tag: String,
    dmg_sha256: Option<String>,
    #[serde(default)]
    linux: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    windows: std::collections::BTreeMap<String, String>,
}

impl PublishedManifest {
    fn select(mut self, target: &str) -> Result<Manifest> {
        let sha256 = if target == "aarch64-apple-darwin" {
            self.dmg_sha256
                .context("Missing macOS disk image checksum")?
        } else {
            self.linux
                .remove(target)
                .or_else(|| self.windows.remove(target))
                .with_context(|| format!("Missing checksum for {target}"))?
        };
        let manifest = Manifest {
            upstream: self.upstream,
            revision: self.revision,
            tag: self.tag,
            sha256,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

impl TryFrom<PublishedManifest> for Manifest {
    type Error = anyhow::Error;

    fn try_from(value: PublishedManifest) -> Result<Self> {
        value.select(crate::FORK_TARGET)
    }
}

impl Manifest {
    pub fn archive_url(&self) -> String {
        format!(
            "{RELEASES}/download/{}/codex-{FORK_TARGET}.{ARCHIVE_EXT}",
            self.tag
        )
    }

    /// Return the validated release version without the Git tag prefix.
    pub fn version(&self) -> &str {
        let Some(version) = self.tag.strip_prefix('v') else {
            unreachable!("validated fork manifest tag")
        };
        version
    }

    pub fn validate(&self) -> Result<()> {
        let version = stable(&self.upstream)?;
        ensure!(
            self.tag.starts_with('v') && fork_version(&self.tag) == Some((version, self.revision)),
            "Fork release tag does not match its manifest"
        );
        ensure!(
            self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
            "Invalid SHA-256 in the release manifest"
        );
        Ok(())
    }
}

pub fn newer_release(installed: &str, manifest: &Manifest) -> Result<Option<String>> {
    let current = release_version(installed).context("Invalid installed daemon version")?;
    manifest.validate()?;
    let version = manifest.version();
    let target = release_version(version).context("Invalid fork release version")?;
    Ok((target > current).then(|| version.to_owned()))
}

#[cfg(test)]
mod tests;
