use pretty_assertions::assert_eq;

#[test]
fn ag_fork_revisions_order_numerically_within_each_release() {
    let parse = |version| crate::release_version(version).expect("valid release");
    assert!(parse("0.179.0") < parse("0.179.0+ag.9"));
    assert!(parse("0.179.0+ag.9") < parse("0.179.0+ag.10"));
    assert!(parse("0.179.0+ag.10") < parse("0.180.0+ag.1"));
    assert_eq!(
        crate::fork_version("v0.179.0+ag.10"),
        Some(parse("0.179.0+ag.10"))
    );
    for malformed in [
        "0.179.0+ag.0",
        "0.179.0+ag.01",
        "0.179.0+dev",
        "0.179.0-alpha.1+ag.1",
    ] {
        assert_eq!(crate::release_version(malformed), None, "{malformed}");
    }
}
