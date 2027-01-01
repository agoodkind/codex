use super::is_newer;
use pretty_assertions::assert_eq;

#[test]
fn is_newer_compares_plain_semver() {
    assert_eq!(is_newer("1.2.4", "1.2.3"), Some(true));
    assert_eq!(is_newer("1.2.3", "1.2.4"), Some(false));
    assert_eq!(is_newer("1.2.3-beta.1", "1.2.2"), None);
}
