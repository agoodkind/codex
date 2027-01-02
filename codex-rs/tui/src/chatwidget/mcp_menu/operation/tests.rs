use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_mcp_retry_skips_saved_settings_and_replaced_registrations() {
    let mut row = Server {
        target: Target {
            name: "docs".to_owned(),
            revision: "v1".to_owned(),
            environment_id: None,
            plugin_id: None,
        },
        source: "User".to_owned(),
        enabled: true,
        user_enabled: Some(true),
        project_enabled: Some(true),
        location: None,
        restriction: None,
        enterprise: false,
        oauth: false,
        status: Some(Status::Starting),
    };
    let saved = row.clone();
    row.target.name = "tools".into();
    row.project_enabled = None;
    let mut replaced = row.clone();
    replaced.target.name = "other".into();
    let targets = vec![
        row.target.clone(),
        saved.target.clone(),
        replaced.target.clone(),
    ];
    replaced.target.revision = "v2".into();
    let operation = Operation {
        id: Uuid::new_v4(),
        intent: Intent::Run(Action::EnableProject, targets),
        started: Instant::now(),
        from_menu: true,
        response: Some(Ok(McpManageResponse {
            servers: vec![],
            messages: vec!["Enabled docs.".into()],
            errors: vec![
                "Could not enable tools.".into(),
                "Registration changed.".into(),
            ],
        })),
    };
    let expected = row.target.clone();
    let Intent::Run(Action::EnableProject, retry) = operation.retry(&[saved, row, replaced]) else {
        panic!("Expected a project retry");
    };
    assert_eq!(retry, vec![expected]);
}
