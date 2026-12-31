use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_server_notice_orders_fork_revisions_and_accepts_legacy_peers() {
    assert_eq!(
        server_version_notice_kind("0.179.0+ag.10", "0.179.0+ag.9"),
        Some(ServerVersionNoticeKind::Older)
    );
    assert_eq!(
        server_version_notice_kind("0.179.0+ag.9", "0.179.0+ag.10"),
        None
    );
    assert_eq!(server_version_notice_kind("0.179.0+ag.10", "0.179.0"), None);
    assert_eq!(
        server_version_notice_kind("0.179.0", "0.178.0+ag.10"),
        Some(ServerVersionNoticeKind::Older)
    );
}
