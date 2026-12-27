//! [ag] Build the terminal configuration from the same layers that selected its presentation.

use super::Config;
use super::ConfigOverrides;
use super::ConfigTomlLoadResult;
use super::LOCAL_FS;
use codex_utils_absolute_path::AbsolutePathBuf;

impl ConfigTomlLoadResult {
    /// Call only when the workspace, launch overrides and managed settings still match.
    pub async fn into_terminal_config(
        self,
        home: AbsolutePathBuf,
        cwd: AbsolutePathBuf,
        mut overrides: ConfigOverrides,
    ) -> std::io::Result<Config> {
        overrides.cwd = Some(cwd.to_path_buf());
        Config::load_config_with_layer_stack(
            LOCAL_FS.as_ref(),
            self.config_toml,
            overrides,
            home,
            self.config_layer_stack,
        )
        .await
    }
}
