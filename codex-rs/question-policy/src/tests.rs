use super::*;
use codex_protocol::approvals::ExecApprovalKind;
use codex_protocol::approvals::ExecPolicyAmendment;
use codex_protocol::approvals::NetworkApprovalContext;
use codex_protocol::approvals::NetworkApprovalProtocol;
use codex_protocol::approvals::NetworkPolicyAmendment;
use codex_protocol::approvals::NetworkPolicyRuleAction;
use codex_protocol::protocol::AgentMessageEvent;

#[test]
fn ag_only_command_approvals_allow_a_restored_launch() {
    assert!(approves_command(&ReviewDecision::Approved));
    assert!(approves_command(&ReviewDecision::ApprovedForSession));
    assert!(approves_command(
        &ReviewDecision::ApprovedExecpolicyAmendment {
            proposed_execpolicy_amendment: ExecPolicyAmendment::new(vec!["pwd".into()]),
        }
    ));
    for decision in [
        ReviewDecision::ApprovedMcpPolicyAmendment,
        ReviewDecision::NetworkPolicyAmendment {
            network_policy_amendment: NetworkPolicyAmendment {
                host: "example.org".into(),
                action: NetworkPolicyRuleAction::Allow,
            },
        },
        ReviewDecision::denied("declined"),
        ReviewDecision::TimedOut,
        ReviewDecision::Abort,
    ] {
        assert!(!approves_command(&decision));
    }
}

#[test]
fn ag_legacy_messages_skip_persistence_only_when_they_include_questions() {
    let mut message = AgentMessageEvent {
        moderation: None,
        message: String::new(),
        phase: None,
        memory_citation: None,
        delivery: None,
        questions: None,
        file_environment: None,
    };
    assert!(!is_legacy_question(&EventMsg::AgentMessage(
        message.clone()
    )));
    message.questions = Some(Vec::new());
    assert!(is_legacy_question(&EventMsg::AgentMessage(message)));
}

#[test]
fn ag_only_blocking_input_without_a_timer_can_transfer() {
    let mut input = RequestUserInputArgs {
        questions: Vec::new(),
        is_blocking: true,
        auto_resolution_ms: None,
    };
    assert!(can_transfer_input(&input));
    input.auto_resolution_ms = Some(0);
    assert!(!can_transfer_input(&input));
    input.auto_resolution_ms = None;
    input.is_blocking = false;
    assert!(!can_transfer_input(&input));
}

fn review(cwd: &PathUri) -> ReviewContext<'_> {
    ReviewContext {
        call_id: "call",
        turn_id: "turn",
        environment_id: "local",
        cwd,
    }
}

#[test]
fn ag_permissions_require_the_original_call_turn_environment_and_directory() {
    let cwd = PathUri::parse("file:///workspace").unwrap();
    let review = review(&cwd);
    let permissions = RequestPermissionsEvent {
        reply_id: None,
        call_id: "call".into(),
        turn_id: "turn".into(),
        environment_id: Some("local".into()),
        started_at_ms: 0,
        reason: None,
        permissions: Default::default(),
        cwd: Some(cwd.clone().into()),
    };
    assert!(review.can_transfer_permissions(&permissions));
    for changed in [
        RequestPermissionsEvent {
            call_id: "another".into(),
            ..permissions.clone()
        },
        RequestPermissionsEvent {
            turn_id: "another".into(),
            ..permissions.clone()
        },
        RequestPermissionsEvent {
            environment_id: None,
            ..permissions.clone()
        },
        RequestPermissionsEvent {
            cwd: None,
            ..permissions.clone()
        },
        RequestPermissionsEvent {
            cwd: Some(PathUri::parse("file:///other").unwrap().into()),
            ..permissions
        },
    ] {
        assert!(!review.can_transfer_permissions(&changed));
    }
}

#[test]
fn ag_command_transfer_excludes_retries_network_requests_and_extra_permissions() {
    let cwd = PathUri::parse("file:///workspace").unwrap();
    let review = review(&cwd);
    let mut command = ExecApprovalRequestEvent {
        model_context: None,
        kind: ExecApprovalKind::Command,
        call_id: "call".into(),
        plugin_id: None,
        script_path: None,
        approval_id: None,
        turn_id: "turn".into(),
        environment_id: Some("local".into()),
        started_at_ms: 0,
        command: vec!["pwd".into()],
        cwd: cwd.clone().into(),
        reason: None,
        network_approval_context: None,
        proposed_execpolicy_amendment: None,
        proposed_network_policy_amendments: None,
        additional_permissions: None,
        available_decisions: None,
        parsed_cmd: Vec::new(),
    };
    assert!(review.can_transfer_command(&command));
    command.approval_id = Some("retry".into());
    assert!(!review.can_transfer_command(&command));
    command.approval_id = None;
    command.network_approval_context = Some(NetworkApprovalContext {
        host: "example.org".into(),
        protocol: NetworkApprovalProtocol::Https,
    });
    assert!(!review.can_transfer_command(&command));
    command.network_approval_context = None;
    command.additional_permissions = Some(Default::default());
    assert!(!review.can_transfer_command(&command));
    command.additional_permissions = None;
    command.environment_id = Some("other".into());
    assert!(!review.can_transfer_command(&command));
}
