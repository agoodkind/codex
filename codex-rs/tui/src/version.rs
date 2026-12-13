/// The current Codex CLI version as embedded at compile time.
pub const CODEX_CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

// [ag] Append the fork revision without changing the protocol version.
pub(crate) const REVISION: &str = match option_env!("CODEX_FORK_REVISION") {
    Some(value) => value,
    None => "",
};
const VERSION: &str = if REVISION.is_empty() {
    CODEX_CLI_VERSION
} else {
    const_format::concatcp!(CODEX_CLI_VERSION, "+ag.", REVISION)
};

// The updater reads the signed Mach-O section without launching the candidate CLI.
#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__TEXT,__codex_version")]
static VERSION_BYTES: [u8; VERSION.len()] = {
    let mut bytes = [0; VERSION.len()];
    bytes.copy_from_slice(VERSION.as_bytes());
    bytes
};

pub fn cli_version() -> &'static str {
    VERSION
}

// [ag] Check that the updater can read the embedded version.
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ag_updater_reads_the_cli_version_from_the_executable() {
    let binary = std::env::current_exe().unwrap();
    let version = codex_app_server_daemon::fork_release::executable_version(&binary).unwrap();
    assert_eq!(version, cli_version());
}
