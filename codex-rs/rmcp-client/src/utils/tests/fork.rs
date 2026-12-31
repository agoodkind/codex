use super::*;
use pretty_assertions::assert_eq;

// [ag] Apply MCP allowlists and explicit overrides to each turn's exports.
#[test]
fn ag_local_mcp_uses_snapshot_for_stdio_and_headers() -> Result<()> {
    let snapshot = EnvironmentSnapshot::from_vars(HashMap::from([
        ("PATH".into(), "/tools".into()),
        ("USER".into(), "before".into()),
        ("SSL_CERT_FILE".into(), "/test.crt".into()),
        ("EXPLICIT".into(), "declared".into()),
        ("PRIVATE".into(), "excluded".into()),
    ]));
    let extra = HashMap::from([(OsString::from("USER"), OsString::from("override"))]);
    let env = local_mcp_environment(&snapshot, Some(extra), &["EXPLICIT".into()])?;
    assert_eq!(env[OsStr::new("PATH")], "/tools");
    assert_eq!(env[OsStr::new("USER")], "override");
    assert_eq!(
        env[OsStr::new("SSL_CERT_FILE")],
        std::path::absolute("/test.crt")?.into_os_string()
    );
    assert_eq!(env[OsStr::new("EXPLICIT")], "declared");
    assert!(!env.contains_key(OsStr::new("PRIVATE")));
    assert!(!env.contains_key(OsStr::new("HOME")));
    let headers = build_default_headers_from(
        Some(&snapshot),
        None,
        Some(HashMap::from([("X-Value".into(), "EXPLICIT".into())])),
    )?;
    assert_eq!(headers["X-Value"], "declared");
    Ok(())
}
