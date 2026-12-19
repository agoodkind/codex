//! Include the startup-cached package release version in executor metadata.

use codex_build_info::BuildInfo;

use crate::protocol::EnvironmentInfo;

pub(super) fn local_environment_info() -> EnvironmentInfo {
    let build = BuildInfo::get();
    let executor_version = if build.is_source_build() {
        env!("CARGO_PKG_VERSION").to_owned()
    } else {
        build.version().to_string()
    };
    EnvironmentInfo {
        executor_version,
        ..EnvironmentInfo::local()
    }
}
