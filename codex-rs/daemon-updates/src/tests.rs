use super::*;
use crate::handoff::Phase;
use crate::handoff::Recovery;
use pretty_assertions::assert_eq;

#[test]
fn ag_manifest_selects_only_the_requested_archive() -> Result<()> {
    let mut metadata = serde_json::json!({
        "upstream":"1.0.0", "revision":1, "tag":"v1.0.0+ag.1", "sha256":"a".repeat(64)
    });
    let select = |value: &serde_json::Value, target: &str| {
        serde_json::from_value::<PublishedManifest>(value.clone())?.select(target)
    };
    assert_eq!(
        select(&metadata, "aarch64-apple-darwin")?.sha256,
        "a".repeat(64)
    );
    assert!(select(&metadata, "x86_64-unknown-linux-musl").is_err());
    metadata["linux"] = serde_json::json!({
        "x86_64-unknown-linux-musl":"b".repeat(64),
        "aarch64-unknown-linux-musl":"c".repeat(64)
    });
    assert_eq!(
        select(&metadata, "x86_64-unknown-linux-musl")?.sha256,
        "b".repeat(64)
    );
    assert_eq!(
        select(&metadata, "aarch64-unknown-linux-musl")?.sha256,
        "c".repeat(64)
    );
    assert!(select(&metadata, "x86_64-pc-windows-msvc").is_err());
    metadata["windows"] = serde_json::json!({
        "x86_64-pc-windows-msvc":"d".repeat(64),
        "aarch64-pc-windows-msvc":"e".repeat(64)
    });
    assert_eq!(
        select(&metadata, "x86_64-pc-windows-msvc")?.sha256,
        "d".repeat(64)
    );
    assert_eq!(
        select(&metadata, "aarch64-pc-windows-msvc")?.sha256,
        "e".repeat(64)
    );
    Ok(())
}

#[test]
fn ag_selects_fork_revisions_numerically_and_checks_the_tag() {
    let mut release = Manifest {
        upstream: "0.177.3".into(),
        revision: 10,
        tag: "v0.177.3+ag.10".into(),
        sha256: "a".repeat(64),
    };
    assert_eq!(
        newer_release("0.177.3", &release).unwrap().as_deref(),
        Some("0.177.3+ag.10")
    );
    assert!(newer_release("0.178.0", &release).unwrap().is_none());
    assert_eq!(
        newer_release("0.177.3+ag.9", &release).unwrap().as_deref(),
        Some("0.177.3+ag.10")
    );
    assert!(newer_release("0.177.3+ag.10", &release).unwrap().is_none());
    assert!(newer_release("0.178.0+ag.1", &release).unwrap().is_none());
    release.sha256.clear();
    assert!(newer_release("0.177.3+ag.9", &release).is_err());
    release.sha256 = "a".repeat(64);
    release.tag = "v0.177.3+ag.9".into();
    assert!(newer_release("0.177.3+ag.9", &release).is_err());
}

#[test]
fn ag_failed_promotion_keeps_the_successor_available_after_retries() {
    for phase in [Phase::Restarting, Phase::Promoted] {
        assert_eq!(phase.recovery(true, false, 0), Recovery::RetryForward);
        assert_eq!(phase.recovery(true, false, 2), Recovery::ResumePromotion);
        assert_eq!(phase.recovery(true, true, 0), Recovery::ResumePromotion);
    }
}

#[test]
fn ag_partial_handoff_retries_before_reversing_without_restart_loops() {
    assert_eq!(
        Phase::Routing.recovery(true, false, 0),
        Recovery::RetryForward
    );
    assert_eq!(Phase::Routing.recovery(true, false, 2), Recovery::Rollback);
    assert_eq!(Phase::Routing.recovery(true, true, 0), Recovery::Rollback);
    assert_eq!(Phase::Routing.recovery(false, false, 0), Recovery::Rollback);
    for phase in [Phase::Starting, Phase::Reverting, Phase::Reverted] {
        assert_eq!(phase.recovery(true, false, 0), Recovery::Rollback);
    }
}
