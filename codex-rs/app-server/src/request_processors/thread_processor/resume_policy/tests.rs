use super::*;
use codex_protocol::config_types::CollaborationMode;
use codex_protocol::config_types::ModeKind;
use codex_protocol::config_types::Settings;
use codex_protocol::protocol::SessionSource;
use codex_protocol::protocol::TurnEnvironmentSelections;
use codex_utils_absolute_path::test_support::PathBufExt;
use codex_utils_absolute_path::test_support::test_path_buf;
use pretty_assertions::assert_eq;

#[test]
fn collect_resume_override_mismatches_includes_service_tier() {
    let cwd = test_path_buf("/tmp").abs();
    let request = ThreadResumeParams {
        use_search_mcp: None,
        replace_missing_provider: false,
        thread_id: "thread-1".to_string(),
        history: None,
        path: None,
        model: None,
        model_provider: None,
        service_tier: Some(Some("priority".to_string())),
        cwd: None,
        runtime_workspace_roots: None,
        approval_policy: None,
        approvals_reviewer: None,
        sandbox: None,
        permissions: None,
        config: None,
        base_instructions: None,
        developer_instructions: None,
        personality: None,
        exclude_turns: false,
        initial_turns_page: None,
    };
    let config_snapshot = ThreadConfigSnapshot {
        request_country: Default::default(),
        turn_extension_init: Default::default(),
        disabled_plugin_ids: Vec::new(),
        model: "gpt-5".to_string(),
        model_provider_id: "openai".to_string(),
        service_tier: Some("flex".to_string()),
        approval_policy: codex_protocol::protocol::AskForApproval::OnRequest,
        approvals_reviewer: codex_protocol::config_types::ApprovalsReviewer::User,
        permission_profile: codex_protocol::models::PermissionProfile::Disabled,
        full_access: false,
        active_permission_profile: None,
        environments: TurnEnvironmentSelections::new(cwd, Vec::new()),
        workspace_roots: Vec::new(),
        profile_workspace_roots: Vec::new(),
        ephemeral: false,
        reasoning_effort: None,
        reasoning_summary: None,
        personality: None,
        collaboration_mode: CollaborationMode {
            mode: ModeKind::Default,
            settings: Settings {
                model: "gpt-5".to_string(),
                reasoning_effort: None,
                developer_instructions: None,
            },
        },
        session_source: SessionSource::Cli,
        history_mode: Default::default(),
        forked_from_thread_id: None,
        parent_thread_id: None,
        thread_source: None,
        originator: "test_originator".to_string(),
    };

    assert_eq!(
        collect_resume_override_mismatches(
            &request,
            &config_snapshot,
            /* selected_service_tier */ Some("flex"),
        )
        .unwrap(),
        vec!["service_tier requested=Some(\"priority\") active=Some(\"flex\")".to_string()]
    );
}
