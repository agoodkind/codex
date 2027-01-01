use super::*;

pub(super) fn self_contained_project_strip_policy(mitm: &TomlValue) -> bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StripAction {
        strip_request_headers: Vec<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StripPolicy {
        #[serde(default)]
        actions: std::collections::BTreeMap<String, StripAction>,
        #[serde(default)]
        hooks: std::collections::BTreeMap<String, crate::permissions_toml::NetworkMitmHookToml>,
    }

    let Ok(policy) = mitm.clone().try_into::<StripPolicy>() else {
        return false;
    };
    policy.actions.values().all(|action| {
        !action.strip_request_headers.is_empty()
            && action
                .strip_request_headers
                .iter()
                .all(|name| !name.is_empty())
    }) && policy.hooks.values().all(|hook| {
        hook.schemes.is_empty()
            && hook.ports.is_empty()
            && hook.body.is_none()
            && !hook.action.is_empty()
            && hook
                .action
                .iter()
                .all(|name| policy.actions.contains_key(name))
    })
}

pub(crate) fn project_permission_views<'a>(
    layers: impl Iterator<Item = (&'a ConfigLayerSource, &'a TomlValue)>,
) -> Option<(TomlValue, TomlValue)> {
    let layers: Vec<_> = layers
        .filter_map(|(source, config)| Some((source, config.get("permissions")?)))
        .collect();
    if !layers
        .iter()
        .any(|(source, _)| matches!(source, ConfigLayerSource::Project { .. }))
    {
        return None;
    }

    let mut trusted = TomlValue::Table(Default::default());
    let mut effective = trusted.clone();
    for (source, permissions) in layers {
        let overlay = TomlValue::Table(toml::map::Map::from_iter([(
            "permissions".to_string(),
            permissions.clone(),
        )]));
        if !matches!(source, ConfigLayerSource::Project { .. }) {
            merge_toml_values(&mut trusted, &overlay);
        }
        merge_toml_values(&mut effective, &overlay);
    }
    Some((trusted, effective))
}

pub(crate) fn validate_project_mitm_profiles<'a>(
    layers: impl Iterator<Item = (&'a ConfigLayerSource, &'a TomlValue)>,
    managed: impl Iterator<Item = (String, Option<String>, bool)>,
) -> io::Result<()> {
    let Some((trusted, effective)) = project_permission_views(layers) else {
        return Ok(());
    };
    let trusted = trusted.get("permissions").and_then(TomlValue::as_table);
    let effective = effective.get("permissions").and_then(TomlValue::as_table);
    let managed = managed.collect::<Vec<_>>();
    let trusted_mitm = trusted.into_iter().flatten().any(|(_, profile)| {
        profile
            .get("network")
            .and_then(|network| network.get("mitm"))
            .is_some()
    });
    let has_trusted_mitm = trusted_mitm || managed.iter().any(|(_, _, has_mitm)| *has_mitm);
    let profile_names = trusted
        .into_iter()
        .chain(effective)
        .flat_map(|profiles| profiles.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let mut credential_profiles = Vec::new();
    let mut trusted_parents = std::collections::BTreeMap::new();
    let mut effective_parents = std::collections::BTreeMap::new();
    for name in profile_names {
        let original = trusted.and_then(|profiles| profiles.get(name));
        let merged = effective.and_then(|profiles| profiles.get(name));
        let original_mitm = original.and_then(|profile| profile.get("network")?.get("mitm"));
        let merged_mitm = merged.and_then(|profile| profile.get("network")?.get("mitm"));
        let original_hooks = original_mitm.and_then(|mitm| mitm.get("hooks")?.as_table());
        let merged_hooks = merged_mitm.and_then(|mitm| mitm.get("hooks")?.as_table());
        let changed = original_mitm != merged_mitm
            || original_hooks
                .into_iter()
                .flat_map(|hooks| hooks.keys())
                .ne(merged_hooks.into_iter().flat_map(|hooks| hooks.keys()));
        if changed
            && (has_trusted_mitm || !merged_mitm.is_some_and(self_contained_project_strip_policy))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("project configuration cannot change permissions.{name}.network.mitm"),
            ));
        }
        if original_mitm.is_some() {
            credential_profiles.push(name.clone());
        }
        trusted_parents.insert(
            name.clone(),
            original.and_then(|profile| profile.get("extends")).cloned(),
        );
        effective_parents.insert(
            name.clone(),
            merged.and_then(|profile| profile.get("extends")).cloned(),
        );
    }
    // Managed profiles can inherit configured parents. Their own definitions take
    // precedence, and Core separately rejects colliding managed and configured names.
    for (name, parent, has_mitm) in managed {
        if has_mitm {
            credential_profiles.push(name.clone());
        }
        let parent = parent.map(TomlValue::String);
        trusted_parents.insert(name.clone(), parent.clone());
        effective_parents.insert(name, parent);
    }
    let mut visited = std::collections::BTreeSet::new();
    while let Some(name) = credential_profiles.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        let trusted_parent = trusted_parents.get(&name).and_then(Option::as_ref);
        let effective_parent = effective_parents.get(&name).and_then(Option::as_ref);
        if trusted_parent != effective_parent {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("project configuration cannot change inheritance of MITM profile {name}"),
            ));
        }
        if let Some(parent) = trusted_parent.and_then(TomlValue::as_str) {
            credential_profiles.push(parent.to_string());
        }
    }
    Ok(())
}

pub(super) fn sanitize_project_config(
    config: &mut TomlValue,
    credential_broker: CredentialBrokerProjectState,
    trusted_provider_env_keys: &[String],
) -> Vec<String> {
    let Some(table) = config.as_table_mut() else {
        return Vec::new();
    };

    let credential_broker_configured =
        credential_broker != CredentialBrokerProjectState::Unconfigured;
    let mut ignored_keys = Vec::new();
    for key in PROJECT_LOCAL_CONFIG_DENYLIST {
        if table.remove(*key).is_some() {
            ignored_keys.push((*key).to_string());
        }
    }
    if let Some(features) = table.get_mut("features").and_then(TomlValue::as_table_mut) {
        if credential_broker == CredentialBrokerProjectState::Enabled
            && features.remove("shell_snapshot").is_some()
        {
            ignored_keys.push("features.shell_snapshot".to_string());
        }
        // Serde also accepts positional arrays for these structs. Project overrides
        // must use named settings so the user-only fields below can be filtered.
        if features.get("guardianv3").is_some_and(TomlValue::is_array) {
            features.remove("guardianv3");
            ignored_keys.push("features.guardianv3".to_string());
        }
        if let Some(guardian) = features
            .get_mut("guardianv3")
            .and_then(TomlValue::as_table_mut)
        {
            for key in [
                "max_instruction_tokens",
                "shadow_board_limit_mib",
                "shadow_enabled",
                "shadow_variant_split",
            ] {
                if guardian.remove(key).is_some() {
                    ignored_keys.push(format!("features.guardianv3.{key}"));
                }
            }
            for (section, key) in [
                ("housekeeper", "routing_instructions"),
                ("reviewer", "retrieval_instructions"),
            ] {
                if guardian.get(section).is_some_and(TomlValue::is_array) {
                    guardian.remove(section);
                    ignored_keys.push(format!("features.guardianv3.{section}"));
                } else if let Some(settings) =
                    guardian.get_mut(section).and_then(TomlValue::as_table_mut)
                    && settings.remove(key).is_some()
                {
                    ignored_keys.push(format!("features.guardianv3.{section}.{key}"));
                }
            }
        }
        if let Some(multi_agent) = features
            .get_mut("multi_agent_v2")
            .and_then(TomlValue::as_table_mut)
            && multi_agent.remove("message_board_remote").is_some()
        {
            ignored_keys.push("features.multi_agent_v2.message_board_remote".to_string());
        }
        for key in [
            "respect_system_proxy",
            "system_proxy_fallback",
            "credential_masking",
            // A quoted dotted key is a literal feature name, outside the table above.
            "guardianv3.shadow_enabled",
        ] {
            if features.remove(key).is_some() {
                ignored_keys.push(format!("features.{key}"));
            }
        }
        if credential_broker_configured
            && features
                .get("network_proxy")
                .is_some_and(|network_proxy| network_proxy.as_bool().is_some())
        {
            features.remove("network_proxy");
            ignored_keys.push("features.network_proxy".to_string());
        } else if let Some(network_proxy) = features
            .get_mut("network_proxy")
            .and_then(TomlValue::as_table_mut)
        {
            if network_proxy.remove("credential_broker").is_some() {
                ignored_keys.push("features.network_proxy.credential_broker".to_string());
            }
            if network_proxy.remove("credentials").is_some() {
                ignored_keys.push("features.network_proxy.credentials".to_string());
            }
            if credential_broker_configured && network_proxy.remove("enabled").is_some() {
                ignored_keys.push("features.network_proxy.enabled".to_string());
            }
        }
    }
    if credential_broker == CredentialBrokerProjectState::Enabled
        && let Some(policy) = table
            .get_mut("shell_environment_policy")
            .and_then(TomlValue::as_table_mut)
    {
        if policy.remove("experimental_use_profile").is_some() {
            ignored_keys.push("shell_environment_policy.experimental_use_profile".to_string());
        }
        let environment_keys_match = |left: &str, right: &str| {
            left == right || cfg!(windows) && left.eq_ignore_ascii_case(right)
        };
        if let Some(overrides) = policy.get_mut("set").and_then(TomlValue::as_table_mut) {
            overrides.retain(|key, _| {
                if key.eq_ignore_ascii_case("ZDOTDIR")
                    || key.eq_ignore_ascii_case("BASH_ENV")
                    || is_credential_broker_provider_env_key(key)
                    || trusted_provider_env_keys
                        .iter()
                        .any(|provider_key| environment_keys_match(key, provider_key))
                {
                    ignored_keys.push(format!("shell_environment_policy.set.{key}"));
                    false
                } else {
                    true
                }
            });
        }
    }
    // Repository contents must not turn an ordinary key into a permission increase.
    if let Some(chat) = table
        .get_mut("tui")
        .and_then(|tui| tui.get_mut("keymap"))
        .and_then(|keymap| keymap.get_mut("chat"))
        .and_then(TomlValue::as_table_mut)
    {
        for key in ["previous_permission_mode", "next_permission_mode"] {
            if chat.remove(key).is_some() {
                ignored_keys.push(format!("tui.keymap.chat.{key}"));
            }
        }
    }

    ignored_keys
}

pub(super) fn project_ignored_config_keys_warning(
    dot_codex_folder: &AbsolutePathBuf,
    ignored_keys: &[String],
) -> String {
    let config_path = dot_codex_folder.join(CONFIG_TOML_FILE);
    let ignored_keys = ignored_keys.join(", ");
    format!(
        concat!(
            "Ignored unsupported project-local config keys in {config_path}: {ignored_keys}. ",
            "If you want these settings to apply, manually set them in your ",
            "user-level config.toml."
        ),
        config_path = config_path.display(),
        ignored_keys = ignored_keys,
    )
}
