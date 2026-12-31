use super::Command;
use super::Completion;
use super::Role;
use super::Update;

#[test]
fn ag_only_a_managed_private_successor_can_promote() {
    let unmanaged = Role::at_startup(false, true, true);
    assert_eq!(unmanaged.command("promote:1"), Command::Ignore);
    assert_eq!(unmanaged.command("transfer:counts"), Command::Ignore);
    for (successor, private) in [(false, false), (false, true), (true, false)] {
        let public = Role::at_startup(true, successor, private);
        assert_eq!(public, Role::Public);
        assert_eq!(public.command("promote:1"), Command::Ignore);
        assert_eq!(public.command("transfer:counts"), Command::Control);
    }
    let standby = Role::at_startup(true, true, true);
    assert_eq!(standby.command("promote:1"), Command::Promote);
    assert_eq!(standby.command("transfer:counts"), Command::Control);
}

#[test]
fn ag_standby_returns_chats_instead_of_preparing_an_idle_restart() {
    assert!(!Role::Standby.accepts_prepare(false, false));
    assert_eq!(Role::Standby.update(false, false), Update::ReturnChats);
    assert!(Role::Public.accepts_prepare(false, false));
    assert_eq!(Role::Public.update(false, false), Update::Drain);
    for role in [Role::Standby, Role::Public] {
        assert_eq!(role.update(true, false), Update::Ignore);
        assert_eq!(role.update(false, true), Update::Ignore);
        assert!(!role.accepts_prepare(true, false));
        assert!(!role.accepts_prepare(false, true));
    }
}

#[test]
fn ag_cancelled_update_resumes_only_without_a_shutdown_request() {
    assert_eq!(Completion::decide(false, false), Completion::Resume);
    assert_eq!(Completion::decide(false, true), Completion::KeepStopping);
    assert_eq!(Completion::decide(true, false), Completion::Shutdown);
    assert_eq!(Completion::decide(true, true), Completion::Shutdown);
}
