//! [ag] Accept only the bundled desktop commands with their expected registration source.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

pub const NODE_SERVER: &str = "node_repl";
pub const BUNDLED_COMMAND: &str =
    "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl";
pub const SKY_CLIENT: &str = "computer-use/Codex Computer Use.app/Contents/SharedSupport/SkyComputerUseClient.app/Contents/MacOS/SkyComputerUseClient";
pub const HISTORY_LAUNCHER: &str = "./bin/computer-use-client-launcher";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopTool {
    Node,
    ComputerUse,
    ComputerHistory,
}

pub enum Source<'a> {
    Config,
    Plugin(&'a str),
}

pub struct Registration<'a> {
    pub name: &'a str,
    pub source: Source<'a>,
    pub command: &'a str,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: Option<&'a HashMap<String, String>>,
}

impl Registration<'_> {
    pub fn identify<'a>(
        self,
        home: &Path,
        mut env_vars: impl ExactSizeIterator<Item = &'a str>,
    ) -> Option<DesktopTool> {
        let Self {
            name,
            source,
            command,
            args,
            cwd,
            env,
        } = self;
        match (name, source) {
            (NODE_SERVER, Source::Config)
                if command == BUNDLED_COMMAND
                    && args.is_empty()
                    && cwd.is_none()
                    && env?
                        .get("BROWSER_USE_AVAILABLE_BACKENDS")?
                        .split(',')
                        .any(|name| name.trim() == "chrome") =>
            {
                Some(DesktopTool::Node)
            }
            ("computer-use", Source::Config)
                if Path::new(command) == home.join(SKY_CLIENT)
                    && args == ["mcp"]
                    && cwd.is_none_or(|path| path == Path::new("."))
                    && env.is_none_or(HashMap::is_empty)
                    && env_vars.len() == 0 =>
            {
                Some(DesktopTool::ComputerUse)
            }
            ("computer-history", Source::Plugin(plugin))
                if plugin == "computer-history@openai-bundled"
                    && command == HISTORY_LAUNCHER
                    && args == ["computer-history", "mcp"]
                    && cwd?.parent()?
                        == home.join("plugins/cache/openai-bundled/computer-history")
                    && env.is_none_or(HashMap::is_empty)
                    && env_vars.all(|var| var == "CODEX_HOME") =>
            {
                Some(DesktopTool::ComputerHistory)
            }
            _ => None,
        }
    }
}

impl DesktopTool {
    // Build the command from fixed values. The history plugin's shell script
    // normally starts this client with the computer-history subcommand.
    pub fn executable(self, home: &Path) -> (PathBuf, &'static str, &'static [&'static str]) {
        match self {
            Self::Node => (PathBuf::from(BUNDLED_COMMAND), "node_repl", &[]),
            Self::ComputerUse => (
                home.join(SKY_CLIENT),
                "com.openai.sky.CUAService.cli",
                &["mcp"],
            ),
            Self::ComputerHistory => (
                home.join(SKY_CLIENT),
                "com.openai.sky.CUAService.cli",
                &["computer-history", "mcp"],
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reuse {
    Host,
    Session,
    Neither,
}

/// HTTP retries skip local servers. Other refreshes can reuse a session only for the same tool.
pub fn reuse(previous: DesktopTool, current: Option<DesktopTool>, retry_only: bool) -> Reuse {
    if retry_only {
        Reuse::Host
    } else if current == Some(previous) {
        Reuse::Session
    } else {
        Reuse::Neither
    }
}
