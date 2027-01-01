use super::*;

pub enum Signer {
    Fork,
    OpenAi(String),
}

impl Signer {
    pub fn for_path(path: &Path) -> Result<Self> {
        let path = path
            .to_str()
            .context("Invalid executable path")?
            .trim_start_matches("./");
        let identifier = match path {
            "bin/codex" => return Ok(Self::Fork),
            "bin/codex-exec-server" => "codex-exec-server",
            "bin/codex-code-mode-host" => "codex-code-mode-host",
            "codex-path/rg" => "com.openai.codex.rg",
            "codex-resources/voice/bin/codex-voice-host" => "com.openai.codex.voice-host",
            _ => {
                let name = path
                    .strip_prefix("codex-resources/voice/lib/")
                    .or_else(|| path.strip_prefix("codex-resources/voice/plugins/"))
                    .with_context(|| format!("Unexpected executable {path}"))?;
                ensure!(
                    name.ends_with(".dylib")
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                    "Invalid voice library name"
                );
                return Ok(Self::OpenAi(format!("com.openai.codex.voice.{name}")));
            }
        };
        Ok(Self::OpenAi(identifier.to_owned()))
    }

    pub fn requirement(&self, fork_team: Option<&str>) -> Result<String> {
        let (team, identifier) = match self {
            Self::Fork => {
                let team = fork_team.context("Build with CODEX_FORK_TEAM_ID")?;
                ensure!(
                    team.len() == 10
                        && team
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                    "Invalid CODEX_FORK_TEAM_ID"
                );
                (team, "com.agoodkind.codex.codex")
            }
            Self::OpenAi(identifier) => ("2DC432GLL2", identifier.as_str()),
        };
        Ok(format!(
            r#"anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized"#
        ))
    }
}
