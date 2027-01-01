//! [ag] Preserve layer precedence and the first occurrence of each skill root.

use super::*;

pub(super) fn roots_from_layer_stack<'a>(
    config_layer_stack: &ConfigLayerStack,
    home_dir: Option<&AbsolutePathBuf>,
    repository_file_system: Option<&'a dyn EnvironmentAccess>,
    host: &'a dyn EnvironmentAccess,
) -> Vec<HostSkillRoot<'a>> {
    let mut roots = Vec::new();

    for layer in config_layer_stack.all_layers_high_to_low() {
        let Some(config_folder) = layer.config_folder() else {
            continue;
        };

        match &layer.name {
            ConfigLayerSource::Project { .. } => {
                if let Some(repository_file_system) = repository_file_system {
                    roots.push(HostSkillRoot::host(
                        config_folder.join(SKILLS_DIR_NAME),
                        SkillScope::Repo,
                        repository_file_system,
                    ));
                }
            }
            ConfigLayerSource::User { .. } => {
                // Deprecated user skills location (`$CODEX_HOME/skills`), kept for backward
                // compatibility.
                roots.push(HostSkillRoot::host(
                    config_folder.join(SKILLS_DIR_NAME),
                    SkillScope::User,
                    host,
                ));

                if let Some(home_dir) = home_dir {
                    roots.push(HostSkillRoot::host(
                        home_dir.join(AGENTS_DIR_NAME).join(SKILLS_DIR_NAME),
                        SkillScope::User,
                        host,
                    ));
                }

                roots.push(HostSkillRoot::host(
                    system_cache_root_dir(&config_folder),
                    SkillScope::System,
                    host,
                ));
            }
            ConfigLayerSource::System { .. } => {
                roots.push(HostSkillRoot::host(
                    config_folder.join(SKILLS_DIR_NAME),
                    SkillScope::Admin,
                    host,
                ));
            }
            ConfigLayerSource::PackagedDefaults { .. }
            | ConfigLayerSource::Mdm { .. }
            | ConfigLayerSource::EnterpriseManaged { .. }
            | ConfigLayerSource::SessionFlags
            | ConfigLayerSource::LegacyManagedConfigTomlFromFile { .. }
            | ConfigLayerSource::LegacyManagedConfigTomlFromMdm => {}
        }
    }

    roots
}

pub(super) fn dedupe_skill_roots_by_path(roots: &mut Vec<HostSkillRoot>) {
    let mut seen = HashSet::new();
    roots.retain(|root| seen.insert(root.path.clone()));
}
