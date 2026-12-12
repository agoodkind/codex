/// The current Codex CLI version as embedded at compile time.
pub const CODEX_CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The CLI and startup banner display the fork revision separately from server negotiation.
pub fn cli_version() -> &'static str {
    static VERSION: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| match option_env!("CODEX_FORK_REVISION") {
            Some(revision) => format!("{CODEX_CLI_VERSION}+ag.{revision}"),
            None => CODEX_CLI_VERSION.to_owned(),
        });
    VERSION.as_str()
}
