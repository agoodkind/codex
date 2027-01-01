use super::*;
use crate::delegation::Coordinator;
use crate::delegation::Extension;
use crate::spawn::Preference;
use crate::spawn::Providers;
use codex_protocol::ToolName;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SubAgentSource;
use std::collections::BTreeMap;

#[test]
fn ag_only_root_coordinators_get_the_selected_file_and_web_access() {
    let root = SessionSource::Cli;
    let worker = SessionSource::SubAgent(SubAgentSource::Review);
    assert_eq!(Coordinator::select(&root, Some(ModeKind::Plan)), None);
    for level in codex_protocol::delegation::CoordinationLevel::ALL {
        for bits in 0..8 {
            let access = codex_protocol::delegation::Coordination {
                level,
                inspect: bits & 1 != 0,
                web: bits & 2 != 0,
                commands: bits & 4 != 0,
            };
            let mode = access.mode();
            let coordinator = Coordinator::select(&root, Some(mode)).unwrap();
            assert_eq!(coordinator.inspection(true), access.inspect);
            assert_eq!(coordinator.web(), access.web);
            assert_eq!(coordinator.commands(), access.commands);
            assert!(Coordinator::select(&worker, Some(mode)).is_none());
        }
    }
    for mode in ModeKind::DELEGATION_MODES {
        assert_eq!(Coordinator::select(&worker, Some(mode)), None);
        let coordinator = Coordinator::select(&root, Some(mode)).unwrap();
        assert!(!coordinator.inspection(false));
        assert_eq!(
            coordinator.inspection(true),
            matches!(mode, ModeKind::DelegationFiles | ModeKind::DelegationWeb)
        );
        let search = ToolName::namespaced("web", "run");
        let route =
            |enabled| coordinator.extension(&search, MultiAgentVersion::V2, None, || enabled);
        assert_eq!(
            route(true) == Extension::Search,
            mode == ModeKind::DelegationWeb
        );
        assert_eq!(route(false), Extension::Hidden);
    }
}

#[test]
fn ag_channels_require_v3_and_the_registered_namespace() {
    let coordinator = Coordinator::select(&SessionSource::Cli, Some(ModeKind::Delegation)).unwrap();
    let route = |version, namespace, tool| {
        coordinator.extension(
            &ToolName::namespaced(namespace, tool),
            version,
            Some("team"),
            || true,
        )
    };
    for tool in ["post", "subscribe", "unsubscribe"] {
        assert_eq!(
            route(MultiAgentVersion::V3, "team", tool),
            Extension::Channel
        );
        assert_eq!(
            route(MultiAgentVersion::V3, "other", tool),
            Extension::Hidden
        );
        assert_eq!(
            route(MultiAgentVersion::V2, "team", tool),
            Extension::Hidden
        );
    }
    assert_eq!(
        route(MultiAgentVersion::V3, "team", "run"),
        Extension::Hidden
    );
}

#[test]
fn ag_plan_preview_cannot_change_modes() {
    let access = |source| PlanAccess::select(&source, false, true, true);
    assert_eq!(access(SessionSource::Cli), PlanAccess::Interactive);
    assert_eq!(access(SessionSource::VSCode), PlanAccess::Interactive);
    assert_eq!(
        access(SessionSource::Custom("thread_sample".into())),
        PlanAccess::Preview
    );
    assert_eq!(access(SessionSource::Exec), PlanAccess::Hidden);
    for (restricted, elicitation, instructions) in [
        (true, true, true),
        (false, false, true),
        (false, true, false),
    ] {
        assert_eq!(
            PlanAccess::select(&SessionSource::Cli, restricted, elicitation, instructions),
            PlanAccess::Hidden
        );
    }
}

#[test]
fn ag_blocking_questions_exclude_nested_tools_and_async_messages() {
    let blocking = Questions {
        enabled: true,
        blocking_only: true,
        restricted: false,
    };
    assert_eq!(blocking.picker(), Some(Picker::DirectModelOnly));
    assert!(!blocking.async_picker());
    assert!(!blocking.async_messages(true, true));
    let restricted = Questions {
        restricted: true,
        ..blocking
    };
    assert_eq!(restricted.picker(), None);
    let background = Questions {
        blocking_only: false,
        ..restricted
    };
    assert_eq!(background.picker(), Some(Picker::Discoverable));
    assert!(!background.async_picker());
    assert!(!background.coordinator_picker());
    assert!(background.async_messages(false, true));
    assert!(
        !Questions {
            enabled: false,
            ..background
        }
        .async_picker()
    );
}

#[test]
fn ag_a_single_secret_requires_a_blocking_question() {
    let question = |is_secret| RequestUserInputQuestion {
        id: "id".into(),
        header: "header".into(),
        question: "question".into(),
        is_other: false,
        is_secret,
        options: None,
    };
    assert!(can_ask_in_background(&[question(false)]));
    assert!(!can_ask_in_background(&[question(false), question(true)]));
}

#[test]
fn ag_forced_child_model_cannot_return_through_a_catalog_override() {
    let forced = Providers::select("current", false, true, Some(("other", Preference::Force)));
    assert!(!forced.lookup(true));
    assert!(forced.shared_by_default);
    assert!(forced.shared_spawn(true, false));
    assert!(!forced.shared_spawn(false, true));
    let mut catalog = BTreeMap::from([("model".into(), 1), ("model_provider".into(), 2)]);
    spawn::constrain_catalog(&mut catalog, &mut BTreeMap::new());
    assert!(catalog.is_empty());
    assert!(!spawn::allow_required("model", false));
    assert!(!spawn::allow_required("model_provider", true));
}

#[test]
fn ag_preferred_provider_keeps_native_spawn_and_allows_explicit_sharing() {
    let choice = Some(("other", Preference::Prefer));
    let preferred = Providers::select("current", false, true, choice);
    assert!(preferred.lookup(false));
    assert!(preferred.prefer_other);
    assert!(!preferred.shared_by_default);
    assert!(preferred.shared_spawn(true, true));
    assert!(!preferred.shared_spawn(true, false));
    assert!(Providers::select("current", true, true, choice).shared_by_default);
    assert!(!Providers::select("current", true, false, None).shared_by_default);
    let forced = Providers::select("current", false, true, Some(("current", Preference::Force)));
    assert!(!forced.shared_spawn(true, true));
    assert!(!forced.lookup(true));
}

#[test]
fn ag_inspection_skips_large_files_and_preserves_utf8_at_the_output_limit() {
    let mut budget = inspection::SearchBudget::default();
    let mib = 1024 * 1024;
    assert!(!budget.admit(false, mib));
    assert!(!budget.admit(true, mib + 1));
    for _ in 0..8 {
        assert!(budget.admit(true, mib));
    }
    assert!(!budget.admit(true, 1));
    assert!(inspection::valid_literal(" "));
    assert!(!delegation::valid_web_query(" "));
    let prefix = "x".repeat(inspection::MAX_RESULT_BYTES - 1);
    let mut text = format!("{prefix}😊");
    inspection::limit_output(&mut text);
    assert!(text.starts_with(&format!("{prefix}\nOutput truncated.")));
}
