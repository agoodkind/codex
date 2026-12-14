use std::sync::OnceLock;

pub use const_format::concatcp;

pub const CODEX_CLI_VERSION: &str = env!("CARGO_PKG_VERSION");
static VERSION: OnceLock<&'static str> = OnceLock::new();

// [ag] Read the revision in the executable so a new release can reuse the TUI library.
#[macro_export]
macro_rules! initialize_cli_version {
    () => {{
        const REVISION: &str = match option_env!("CODEX_FORK_REVISION") {
            Some(value) => value,
            None => "",
        };
        const VERSION: &str = if REVISION.is_empty() {
            $crate::version::CODEX_CLI_VERSION
        } else {
            $crate::version::concatcp!($crate::version::CODEX_CLI_VERSION, "+ag.", REVISION)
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

        $crate::version::initialize(VERSION);
    }};
}

pub fn initialize(version: &'static str) {
    assert_eq!(*VERSION.get_or_init(|| version), version);
}

pub fn cli_version() -> &'static str {
    // The Rust test harness bypasses main.
    #[cfg(test)]
    initialize_cli_version!();
    VERSION.get().copied().unwrap_or(CODEX_CLI_VERSION)
}

// [ag] Check the version that the updater reads from the signed section.
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ag_updater_reads_the_cli_version_from_the_executable() {
    let binary = std::env::current_exe().unwrap();
    let version = codex_app_server_daemon::fork_release::executable_version(&binary).unwrap();
    assert_eq!(version, cli_version());
    if let Some(revision) = option_env!("CODEX_FORK_REVISION").filter(|s| !s.is_empty()) {
        assert_eq!(version, format!("{CODEX_CLI_VERSION}+ag.{revision}"));
    }
}
