use super::*;
use desktop::DesktopTool;
use desktop::Registration;
use desktop::Reuse;
use desktop::Source;
use std::path::Path;

#[test]
fn ag_desktop_history_requires_the_bundled_plugin_and_expected_environment() {
    let args = ["computer-history".to_owned(), "mcp".to_owned()];
    let registration = |source| Registration {
        name: "computer-history",
        source,
        command: desktop::HISTORY_LAUNCHER,
        args: &args,
        cwd: Some(Path::new(
            "/home/plugins/cache/openai-bundled/computer-history/1.0",
        )),
        env: None,
    };
    let plugin = || Source::Plugin("computer-history@openai-bundled");
    let home = Path::new("/home");
    assert_eq!(
        registration(plugin()).identify(home, ["CODEX_HOME"].into_iter()),
        Some(DesktopTool::ComputerHistory)
    );
    assert_eq!(
        registration(plugin()).identify(home, ["OTHER"].into_iter()),
        None
    );
    assert_eq!(
        registration(Source::Config).identify(home, std::iter::empty()),
        None
    );
    assert_eq!(
        registration(Source::Plugin("other")).identify(home, std::iter::empty()),
        None
    );
}

#[test]
fn ag_host_reuse_distinguishes_http_retries_from_registration_changes() {
    let node = DesktopTool::Node;
    assert_eq!(desktop::reuse(node, None, true), Reuse::Host);
    assert_eq!(desktop::reuse(node, None, false), Reuse::Neither);
    assert_eq!(desktop::reuse(node, Some(node), false), Reuse::Session);
    assert_eq!(
        desktop::reuse(node, Some(DesktopTool::ComputerUse), false),
        Reuse::Neither
    );
}

#[test]
fn ag_only_eligible_local_servers_refresh_after_launch_changes() {
    let mut settings = LaunchSettings {
        enabled: true,
        local: true,
        host_fallback: true,
        host_owned_apps: false,
    };
    assert!(!settings.needs_refresh(|| true, || false));
    assert!(settings.needs_refresh(|| false, || true));
    settings.host_owned_apps = true;
    assert!(settings.needs_refresh(
        || true,
        || panic!("the changed Apps token requires a refresh")
    ));
    for (enabled, local, host_fallback) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        settings.enabled = enabled;
        settings.local = local;
        settings.host_fallback = host_fallback;
        assert!(!settings.needs_refresh(|| true, || true));
    }
}

#[test]
fn ag_reconnect_rejects_the_first_inactive_server() {
    let keys = ["docs", "chat", "files"];
    assert_eq!(inactive_server(&keys, |key| *key == "docs"), Some(&"chat"));
    assert_eq!(inactive_server(&keys, |_| true), None);
}

#[test]
fn ag_project_preferences_respect_locked_paths_and_plugin_ownership() {
    let project: toml::Table = toml::from_str(
        r#"
        [servers]
        docs = false
        malformed = "no"
        ["plugin:local"]
        docs = true
        [unknown]
        files = true
        "#,
    )
    .unwrap();
    let direct = preferences::path("docs", None);
    let selected: Vec<_> =
        preferences::overrides(&project, |parts| parts == direct.as_slice()).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].plugin, Some("local"));
    assert_eq!(selected[0].name, "docs");
    assert!(selected[0].enabled);
}

#[test]
fn ag_task_tools_inherit_memory_and_only_read_disk_for_legacy_threads() {
    let mut original = crate::TaskToolRegistrations::default();
    assert!(original.register(1, false));
    assert!(!original.register(1, false));
    assert!(!original.register(2, true));
    let mut current = original.for_attachment(2);
    assert!(current.available(2, true, || panic!("unexpected capability read")));
    assert!(!current.available(1, true, || panic!("unexpected capability read")));
    current.inherit(&original);
    assert!(current.available(1, false, || panic!("unexpected capability read")));
    assert!(current.available(3, false, || true));
}
