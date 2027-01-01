use super::*;

pub(super) fn insert_layer_by_precedence(
    layers: &mut Vec<ConfigLayerEntry>,
    layer: ConfigLayerEntry,
) {
    match layers
        .iter()
        .position(|existing| existing.name.precedence() > layer.name.precedence())
    {
        Some(index) => layers.insert(index, layer),
        None => layers.push(layer),
    }
}

pub(super) fn requirements_layers_from_legacy_scheme(
    loaded_config_layers: LoadedConfigLayers,
    codex_home: &Path,
) -> io::Result<Vec<RequirementsLayerEntry>> {
    // List the file-backed legacy layer first because requirements layers are
    // composed lowest-precedence to highest-precedence, and MDM has higher
    // precedence than the legacy managed_config.toml file.
    let LoadedConfigLayers {
        managed_config,
        managed_config_from_mdm,
        ..
    } = loaded_config_layers;

    let layer_count =
        usize::from(managed_config.is_some()) + usize::from(managed_config_from_mdm.is_some());
    let mut layers = Vec::with_capacity(layer_count);
    let codex_home = AbsolutePathBuf::from_absolute_path(codex_home)?;
    for (source, config, base_dir) in managed_config
        .map(|c| {
            let base_dir = c.file.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Managed config file {} has no parent directory",
                        c.file.as_path().display()
                    ),
                )
            })?;
            Ok::<_, io::Error>((
                RequirementSource::LegacyManagedConfigTomlFromFile { file: c.file },
                c.managed_config,
                base_dir,
            ))
        })
        .transpose()?
        .into_iter()
        .chain(managed_config_from_mdm.map(|config| {
            (
                RequirementSource::LegacyManagedConfigTomlFromMdm,
                config.managed_config,
                codex_home.clone(),
            )
        }))
    {
        let legacy_config: LegacyManagedConfigToml =
            config.try_into().map_err(|err: toml::de::Error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to parse config requirements as TOML: {err}"),
                )
            })?;

        layers.push(
            RequirementsLayerEntry::from_toml_value(
                source,
                legacy_requirements_to_toml_value(legacy_config)?,
            )
            .with_base_dir(base_dir),
        );
    }

    Ok(layers)
}

pub(super) fn legacy_requirements_to_toml_value(
    legacy: LegacyManagedConfigToml,
) -> io::Result<TomlValue> {
    let LegacyManagedConfigToml {
        approval_policy,
        approvals_reviewer,
        sandbox_mode,
    } = legacy;
    let mut table = toml::map::Map::new();
    if let Some(approval_policy) = approval_policy {
        table.insert(
            "allowed_approval_policies".to_string(),
            toml_value_from_serializable(vec![approval_policy])?,
        );
    }
    if let Some(approvals_reviewer) = approvals_reviewer {
        let mut allowed_reviewers = vec![approvals_reviewer];
        if approvals_reviewer == ApprovalsReviewer::AutoReview {
            allowed_reviewers.push(ApprovalsReviewer::User);
        }
        table.insert(
            "allowed_approvals_reviewers".to_string(),
            toml_value_from_serializable(allowed_reviewers)?,
        );
    }
    if let Some(sandbox_mode) = sandbox_mode {
        let required_mode: SandboxModeRequirement = sandbox_mode.into();
        // Allowing read-only is a requirement for Codex to function correctly.
        // So in this backfill path, we append read-only if it's not already specified.
        let mut allowed_modes = vec![SandboxModeRequirement::ReadOnly];
        if required_mode != SandboxModeRequirement::ReadOnly {
            allowed_modes.push(required_mode);
        }
        table.insert(
            "allowed_sandbox_modes".to_string(),
            toml_value_from_serializable(allowed_modes)?,
        );
    }
    Ok(TomlValue::Table(table))
}

pub(super) fn toml_value_from_serializable<T: serde::Serialize>(value: T) -> io::Result<TomlValue> {
    TomlValue::try_from(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}
