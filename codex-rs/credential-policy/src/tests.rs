use super::*;
use consent::AccessChoice;
use consent::Decision;
use consent::Request;

#[test]
fn ag_only_an_allowed_missing_local_login_can_try_the_shared_keychain() {
    assert_eq!(
        Platform::Mac.after_local(Probe::Missing, true),
        Sharing::TryShared
    );
    assert_eq!(
        Platform::Other.after_local(Probe::Missing, true),
        Sharing::KeepLocal
    );
    for probe in [
        Probe::Found,
        Probe::InteractionRequired,
        Probe::Locked,
        Probe::Failed,
    ] {
        assert_eq!(Platform::Mac.after_local(probe, true), Sharing::KeepLocal);
    }
    for probe in [
        Probe::Missing,
        Probe::InteractionRequired,
        Probe::Locked,
        Probe::Failed,
    ] {
        assert_eq!(Platform::Mac.after_local(probe, false), Sharing::Stop);
    }
    assert_eq!(
        Platform::Mac.after_local(Probe::Found, false),
        Sharing::KeepLocal
    );
}

#[test]
fn ag_auto_reads_can_use_an_existing_file_but_macos_never_falls_back_on_write() {
    for platform in [Platform::Mac, Platform::Other] {
        assert_eq!(
            platform.after_keyring(Mode::Auto, Probe::Found),
            Read::ReturnResult
        );
        assert_eq!(
            platform.after_keyring(Mode::Auto, Probe::Locked),
            Read::ReturnResult
        );
        assert_eq!(
            platform.after_keyring(Mode::Auto, Probe::Missing),
            Read::TryFile
        );
        assert_eq!(
            platform.after_keyring(Mode::Auto, Probe::Failed),
            Read::TryFile
        );
        assert_eq!(
            platform.after_keyring(Mode::Keyring, Probe::Failed),
            Read::ReportKeyringError
        );
        assert!(!platform.allow_auto_file_write(true));
    }
    for mode in [Mode::Auto, Mode::Keyring] {
        assert_eq!(
            Platform::Mac.after_keyring(mode, Probe::InteractionRequired),
            Read::DeferConsent
        );
    }
    assert!(!Platform::Mac.allow_auto_file_write(false));
    assert!(Platform::Other.allow_auto_file_write(false));
}

#[test]
fn ag_mac_logout_separates_explicit_file_storage_from_shared_logins() {
    assert!(Platform::Mac.shared_store(Mode::Auto, true, false));
    assert!(!Platform::Mac.shared_store(Mode::File, true, false));
    assert!(!Platform::Mac.shared_store(Mode::Auto, false, false));
    assert!(Platform::Mac.shared_store(Mode::Keyring, false, true));
    assert_eq!(Platform::Mac.logout(Mode::File), Logout::File);
    assert_eq!(Platform::Mac.logout(Mode::Auto), Logout::LocalKeyring);
    assert_eq!(Platform::Mac.logout(Mode::Keyring), Logout::LocalKeyring);
    for mode in [Mode::File, Mode::Auto, Mode::Keyring] {
        assert_eq!(Platform::Other.logout(mode), Logout::Both);
    }
}

#[test]
fn ag_only_manual_retry_can_repeat_a_declined_or_one_time_request() {
    assert_eq!(
        consent::request(false, false, false),
        Request::ProbeSilently
    );
    for (suppressed, attempted) in [(true, false), (false, true), (true, true)] {
        assert_eq!(
            consent::request(false, suppressed, attempted),
            Request::Skip
        );
        assert_eq!(
            consent::request(true, suppressed, attempted),
            Request::Include
        );
    }
    assert!(consent::remember_attempt(true, true));
    assert!(!consent::remember_attempt(true, false));
    assert!(!consent::remember_attempt(false, true));
}

#[test]
fn ag_only_manual_reminders_reset_temporary_grants() {
    assert_eq!(AccessChoice::Never.decide(true), Decision::Suppress);
    assert_eq!(
        AccessChoice::Later.decide(true),
        Decision::Remind {
            reset_attempts: true
        }
    );
    assert_eq!(
        AccessChoice::Later.decide(false),
        Decision::Remind {
            reset_attempts: false
        }
    );
    assert_eq!(AccessChoice::Proceed.decide(false), Decision::CheckAccess);
}

#[test]
fn ag_startup_requires_explicit_consent_for_keychain_access() {
    for (input, expected) in [
        ("1\n", AccessChoice::Proceed),
        ("2\n", AccessChoice::Later),
        ("3\n", AccessChoice::Never),
        ("\n", AccessChoice::Later),
        ("", AccessChoice::Later),
        ("invalid\n", AccessChoice::Later),
    ] {
        assert_eq!(AccessChoice::from_prompt(input), expected);
    }
}
