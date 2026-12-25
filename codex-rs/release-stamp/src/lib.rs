//! [ag] Compile the release version and commit outside the executable crate.
//!
//! Both values change in every release. A separate crate lets LLD reuse the
//! optimized `codex-cli` modules.

/// Record the release version and commit for this process.
// ThinLTO must not copy the changing values into the caller.
#[inline(never)]
pub fn initialize() {
    codex_build_info::initialize!(embed_version);
}
