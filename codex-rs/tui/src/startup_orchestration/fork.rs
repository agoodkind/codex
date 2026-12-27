//! [ag] Reuse local settings after daemon discovery when startup inputs still match.

use super::*;
use codex_config::ConfigLoadOptions;

pub(super) async fn load_initial_config(
    codex_home: &Path,
    presentation: Option<(AbsolutePathBuf, ConfigTomlLoadResult)>,
    cli_overrides: Vec<(String, toml::Value)>,
    overrides: ConfigOverrides,
    mut options: ConfigLoadOptions,
) -> std::io::Result<Config> {
    if let Some((cwd, bootstrap)) = presentation
        && can_reuse_layers(&cwd, &bootstrap, &overrides, &mut options).await?
    {
        return bootstrap
            .into_terminal_config(
                AbsolutePathBuf::from_absolute_path(codex_home)?,
                cwd,
                overrides,
            )
            .await;
    }
    Ok(load_config_or_exit(
        cli_overrides,
        overrides,
        options.loader_overrides,
        options.cloud_config_bundle,
        options.strict_config,
    )
    .await)
}

async fn can_reuse_layers(
    cwd: &AbsolutePathBuf,
    bootstrap: &ConfigTomlLoadResult,
    overrides: &ConfigOverrides,
    options: &mut ConfigLoadOptions,
) -> std::io::Result<bool> {
    let loader = &options.loader_overrides;
    // OSS selection adds an override after the initial configuration read.
    if overrides.model_provider.is_some() || loader.ignore_managed_requirements {
        return Ok(false);
    }
    // The first screen reader probe can write new animation preferences.
    let layers = &bootstrap.config_layer_stack;
    if !loader.ignore_user_config
        && layers.get_user_config_file().is_some()
        && !layers.effective_user_config().is_some_and(|user| {
            user.get("tui")
                .and_then(|tui| tui.get("screen_reader_detection_done"))
                .is_some()
        })
    {
        return Ok(false);
    }
    let launch_cwd = match overrides.cwd.as_deref().or(loader.default_cwd.as_deref()) {
        Some(path) => AbsolutePathBuf::relative_to_current_dir(path)?,
        None => AbsolutePathBuf::current_dir()?,
    };
    if &launch_cwd != cwd {
        return Ok(false);
    }
    let snapshot = options.cloud_config_bundle.get_snapshot().await;
    if snapshot.binding.is_none()
        && snapshot.config_server.is_none()
        && snapshot
            .bundle
            .as_ref()
            .is_ok_and(|bundle| bundle.as_ref().is_none_or(|bundle| bundle.is_empty()))
    {
        return Ok(true);
    }
    // Apply the exact policy response just read, including any policy lookup error.
    options.cloud_config_bundle = CloudConfigBundleLoader::from_snapshot(snapshot);
    Ok(false)
}

#[cfg(test)]
mod tests;
