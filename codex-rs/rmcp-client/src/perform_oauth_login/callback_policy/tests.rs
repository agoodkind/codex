use super::*;

#[test]
fn parse_oauth_callback_accepts_default_path() {
    let parsed = parse_oauth_callback("/callback?code=abc&state=xyz", "/callback");
    assert!(matches!(parsed, CallbackOutcome::Success(_)));
}

#[test]
fn parse_oauth_callback_preserves_rfc_9207_issuer() {
    let parsed = parse_oauth_callback(
        "/callback?code=abc&state=xyz&iss=https%3A%2F%2Fissuer.example",
        "/callback",
    );
    assert_eq!(
        parsed,
        CallbackOutcome::Success(super::OauthCallbackResult {
            code: "abc".to_string(),
            state: "xyz".to_string(),
            issuer: Some("https://issuer.example".to_string()),
        })
    );
}

#[test]
fn parse_oauth_callback_accepts_custom_path() {
    let parsed = parse_oauth_callback("/oauth/callback?code=abc&state=xyz", "/oauth/callback");
    assert!(matches!(parsed, CallbackOutcome::Success(_)));
}

#[test]
fn parse_oauth_callback_accepts_callback_id_path() {
    let parsed = parse_oauth_callback("/callback/abc123?code=abc&state=xyz", "/callback/abc123");
    assert!(matches!(parsed, CallbackOutcome::Success(_)));
}

#[test]
fn parse_oauth_callback_rejects_missing_callback_id_path() {
    let parsed = parse_oauth_callback("/callback?code=abc&state=xyz", "/callback/abc123");
    assert!(matches!(parsed, CallbackOutcome::Invalid));
}

#[test]
fn parse_oauth_callback_rejects_wrong_path() {
    let parsed = parse_oauth_callback("/callback?code=abc&state=xyz", "/oauth/callback");
    assert!(matches!(parsed, CallbackOutcome::Invalid));
}

#[test]
fn parse_oauth_callback_returns_provider_error() {
    let parsed = parse_oauth_callback(
        "/callback?error=invalid_scope&error_description=scope%20rejected",
        "/callback",
    );

    assert_eq!(
        parsed,
        CallbackOutcome::Error(OAuthProviderError::new(
            Some("invalid_scope".to_string()),
            Some("scope rejected".to_string()),
        ))
    );
}
