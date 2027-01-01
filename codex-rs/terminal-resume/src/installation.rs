use codex_protocol::models::PermissionProfile;
use std::path::Path;

pub const MANAGED_CLI_FROM_HOME: &str = ".codex/packages/agoodkind/current/bin/codex";

// The TUI resolves the native paths before the policy examines the installation.
pub struct Installation<'a> {
    cwd: &'a Path,
    exe: &'a Path,
    managed_home_session: bool,
}

impl<'a> Installation<'a> {
    pub fn check(
        exe: &'a Path,
        cwd: &'a Path,
        project: Option<&Path>,
        user_home: Option<&Path>,
    ) -> Option<Self> {
        if project.is_some_and(|root| exe.starts_with(root)) {
            return None;
        }
        let managed_home_session = exe == cwd.join(MANAGED_CLI_FROM_HOME) && user_home == Some(cwd);
        if !managed_home_session && exe.starts_with(cwd) {
            return None;
        }
        Some(Self {
            cwd,
            exe,
            managed_home_session,
        })
    }

    pub fn check_root(&self, root: &Path, canonical: Option<&Path>) -> Option<()> {
        if self.managed_home_session && (root == self.cwd || canonical == Some(self.cwd)) {
            return Some(());
        }
        if self.exe.starts_with(root) || canonical.is_some_and(|path| self.exe.starts_with(path)) {
            return None;
        }
        Some(())
    }

    pub fn check_permissions(
        &self,
        server: &PermissionProfile,
        local_override: Option<&PermissionProfile>,
    ) -> Option<()> {
        // A pending change revokes the full-access exception.
        if *server == PermissionProfile::Disabled && local_override.is_none() {
            return Some(());
        }
        for profile in std::iter::once(server).chain(local_override) {
            let policy = profile.file_system_sandbox_policy();
            if policy.has_full_disk_write_access()
                || policy.can_write_local_path_with_cwd(self.exe, self.cwd)
                || policy.can_write_local_path_with_cwd(self.exe.parent()?, self.cwd)
            {
                return None;
            }
        }
        Some(())
    }
}

pub fn confirmed_workspace<Cwd: Eq, Roots: Eq>(
    confirmed: bool,
    requested_cwd: &Cwd,
    confirmed_cwd: &Cwd,
    requested_roots: &Roots,
    confirmed_roots: &Roots,
) -> bool {
    confirmed && requested_cwd == confirmed_cwd && requested_roots == confirmed_roots
}
