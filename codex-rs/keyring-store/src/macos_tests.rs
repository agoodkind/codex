//! [ag] Exercise native interaction controls with an in-memory credential provider.

use super::*;
use crate::DefaultKeyringStore;
use keyring::credential as api;
use pretty_assertions::assert_eq;
use std::any::Any;

struct CheckingProvider;

impl api::CredentialBuilderApi for CheckingProvider {
    fn build(
        &self,
        target: Option<&str>,
        service: &str,
        account: &str,
    ) -> keyring::Result<Box<api::Credential>> {
        assert_eq!(
            SecKeychain::user_interaction_allowed().unwrap(),
            service == "interactive"
        );
        if account == "denied" {
            return Err(keyring::Error::PlatformFailure(Box::new(
                SecurityError::from_code(-25308),
            )));
        }
        keyring::mock::default_credential_builder().build(target, service, account)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn ag_silent_operations_restore_keychain_interaction() {
    keyring::set_default_credential_builder(Box::new(CheckingProvider));
    let original = SecKeychain::user_interaction_allowed().unwrap();
    let service = if original { "interactive" } else { "silent" };
    let silent = SilentKeyringStore;
    silent.save("silent", "account", "test").unwrap();
    assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), original);
    assert_eq!(silent.load("silent", "account").unwrap(), None);
    assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), original);
    assert!(!silent.delete("silent", "account").unwrap());
    assert_eq!(SecKeychain::user_interaction_allowed().unwrap(), original);
    let error = silent.load("silent", "denied").unwrap_err();
    assert!(is_interaction_required(&error));
    DefaultKeyringStore.load(service, "account").unwrap();
    if original {
        let _guard = SecKeychain::disable_user_interaction().unwrap();
        silent.load("silent", "account").unwrap();
        assert!(!SecKeychain::user_interaction_allowed().unwrap());
    }
    keyring::set_default_credential_builder(keyring::default::default_credential_builder());
}

#[test]
fn ag_detects_native_keychain_permission_errors() {
    for code in [-128, -25293, -25308, -25315] {
        assert!(is_interaction_required(&platform_error(
            SecurityError::from_code(code)
        )));
    }
    for code in [-25291, -25292, -25300] {
        assert!(!is_interaction_required(&platform_error(
            SecurityError::from_code(code)
        )));
    }
    assert!(!is_interaction_required(&CredentialStoreError::new(
        keyring::Error::NoEntry
    )));
}
