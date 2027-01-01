use super::*;

impl PreparedReconcile {
    pub(super) fn is_staged(&self, id: &PluginId, row: &RemotePluginInstalledItem) -> bool {
        self.pending_updates.get(id).is_some_and(|update| {
            let (remote_id, version) = match update {
                PendingUpdate::Install { bundle, .. } | PendingUpdate::VerifyHooks(bundle) => {
                    (&bundle.remote_id, &bundle.version)
                }
                PendingUpdate::BackfillReceipt { remote_id, version } => (remote_id, version),
            };
            *remote_id == row.plugin.id
                && row.plugin.release.version.as_deref().map(str::trim) == Some(version.as_str())
        })
    }

    pub(super) fn plan(
        store: &PluginStore,
        pending_updates: &mut HashMap<PluginId, PendingUpdate>,
        id: &PluginId,
        row: &RemotePluginInstalledItem,
        selection: BundleSelection<'_>,
    ) -> Result<Option<(ValidatedRemotePluginBundle, StagingContext)>, RemotePluginBundleInstallError>
    {
        let plugin = &row.plugin;
        let version = plugin.release.version.as_deref().map(str::trim);
        let check_hooks = matches!(selection, BundleSelection::All(Some(plugins))
            if id.marketplace_name == REMOTE_WORKSPACE_MARKETPLACE_NAME
                && row.enabled
                && plugins.allows_plugin(&id.as_key()));
        let root = store.plugin_base_root(id);
        let (before, linked) = read_entry_and_link_target(root.as_path())?;
        let hook_trust = match linked.as_ref().unwrap_or(&before) {
            PluginStoreEntryState::Remote {
                id: remote_id,
                version: Some(local),
            } if *remote_id == plugin.id && Some(local.as_str()) == version => {
                if !check_hooks {
                    pending_updates.remove(id);
                    return Ok(None);
                }
                let marker = root.join(pending_hook_trust_file(remote_id, local));
                if !marker.as_path().is_file() {
                    pending_updates.remove(id);
                    return Ok(None);
                }
                HookTrustPlan::VerifyOnly
            }
            // Local plugins must not share a marketplace and name with a remote plugin.
            PluginStoreEntryState::MissingReceipt { version: local }
                if Some(local.as_str()) == version
                    && validated_install_manifest(
                        root.join(local).as_path(),
                        InstallManifest::OnDisk,
                        id,
                    )
                    .is_ok() =>
            {
                pending_updates.insert(
                    id.clone(),
                    PendingUpdate::BackfillReceipt {
                        remote_id: plugin.id.clone(),
                        version: local.clone(),
                    },
                );
                return Ok(None);
            }
            PluginStoreEntryState::Remote { .. }
            | PluginStoreEntryState::Symlink { .. }
            | PluginStoreEntryState::MissingReceipt { .. }
            | PluginStoreEntryState::Replaceable { .. }
            | PluginStoreEntryState::Absent => {
                if check_hooks {
                    HookTrustPlan::InstallAndVerify
                } else {
                    HookTrustPlan::Skip
                }
            }
        };
        let bundle = validate_remote_plugin_bundle(
            &plugin.id,
            &id.marketplace_name,
            plugin.scope,
            &plugin.name,
            version,
            &plugin.release.archive_download,
            plugin.release.app_manifest.clone(),
        )?;
        Ok(Some((bundle, StagingContext { before, hook_trust })))
    }
}
