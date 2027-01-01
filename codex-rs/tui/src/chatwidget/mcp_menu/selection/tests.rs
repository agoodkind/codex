use super::*;

#[test]
fn ag_bulk_actions_filter_servers_and_named_actions_reject_ambiguous_environments() {
    let local = Server {
        target: Target {
            name: "docs".into(),
            environment_id: None,
            plugin_id: None,
            revision: "1".into(),
        },
        source: "local".into(),
        location: None,
        enabled: true,
        user_enabled: None,
        project_enabled: None,
        restriction: None,
        oauth: false,
        enterprise: false,
        status: Some(Status::Failed),
    };
    let mut other = local.clone();
    other.target.environment_id = Some("remote".into());
    other.enterprise = true;
    other.restriction = Some("managed".into());
    let rows = [local.clone(), other];
    assert_eq!(
        targets(&rows, Action::Reconnect, "all"),
        Ok(vec![local.target.clone()])
    );
    assert_eq!(
        targets(&rows, Action::DisableProject, "all"),
        Ok(vec![local.target])
    );
    assert!(targets(&rows, Action::EnableProject, "all").is_err());
    assert!(
        targets(&rows, Action::Reconnect, "docs")
            .unwrap_err()
            .contains("Multiple servers")
    );
    assert!(
        targets(&rows, Action::Reconnect, "other")
            .unwrap_err()
            .contains("Unknown MCP server")
    );
}
