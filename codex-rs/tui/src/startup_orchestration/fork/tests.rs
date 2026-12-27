use super::*;
use codex_config::CloudConfigBundleLoadError;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_daemon_launch_reuses_presentation_and_applies_model_override() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let cwd = AbsolutePathBuf::from_absolute_path(home.path())?;
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        "model = 'saved'\ndisable_paste_burst = true\n[tui]\nscreen_reader_detection_done = false\n",
    )?;
    let loader = LoaderOverrides::without_managed_config_for_tests();
    let bootstrap =
        load_config_toml_with_layer_stack(home.path(), Some(&cwd), Vec::new(), loader.clone())
            .await?;
    let mut overrides = ConfigOverrides {
        cwd: Some(cwd.to_path_buf()),
        model: Some("launch-model".to_string()),
        ..Default::default()
    };
    let mut options = ConfigLoadOptions::from(loader);
    assert!(can_reuse_layers(&cwd, &bootstrap, &overrides, &mut options).await?);
    overrides.model_provider = Some("ollama".to_string());
    assert!(!can_reuse_layers(&cwd, &bootstrap, &overrides, &mut options).await?);
    overrides.model_provider = None;
    let other = tempfile::tempdir()?;
    let other = AbsolutePathBuf::from_absolute_path(other.path())?;
    assert!(!can_reuse_layers(&other, &bootstrap, &overrides, &mut options).await?);
    // A second read would discard the presentation setting.
    std::fs::write(&path, "disable_paste_burst = false\n")?;
    let config = load_initial_config(
        home.path(),
        Some((cwd.clone(), bootstrap)),
        Vec::new(),
        overrides,
        options,
    )
    .await?;
    assert_eq!(config.cwd, cwd);
    assert_eq!(config.model.as_deref(), Some("launch-model"));
    assert!(config.disable_paste_burst);
    Ok(())
}

#[tokio::test]
async fn ag_daemon_launch_retains_policy_errors_for_the_full_loader() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let cwd = AbsolutePathBuf::from_absolute_path(home.path())?;
    std::fs::write(
        home.path().join("config.toml"),
        "[tui]\nscreen_reader_detection_done = true\n",
    )?;
    let loader = LoaderOverrides::without_managed_config_for_tests();
    let bootstrap =
        load_config_toml_with_layer_stack(home.path(), Some(&cwd), Vec::new(), loader.clone())
            .await?;
    let mut options = ConfigLoadOptions {
        cloud_config_bundle: CloudConfigBundleLoader::new(async {
            Err(CloudConfigBundleLoadError::login_required(
                "Sign in to continue",
            ))
        }),
        ..ConfigLoadOptions::from(loader)
    };
    let overrides = ConfigOverrides {
        cwd: Some(cwd.to_path_buf()),
        ..Default::default()
    };
    assert!(!can_reuse_layers(&cwd, &bootstrap, &overrides, &mut options).await?);
    assert!(
        options
            .cloud_config_bundle
            .get()
            .await
            .unwrap_err()
            .requires_login()
    );
    Ok(())
}
