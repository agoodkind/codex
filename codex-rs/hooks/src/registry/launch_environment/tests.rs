use super::*;

#[test]
fn ag_hook_runtime_reuses_only_matching_launch_exports() {
    let current = [
        ("PATH".into(), "/original".into()),
        ("MARK".into(), "".into()),
    ];
    let launch = HashMap::from([
        ("MARK".to_owned(), "".to_owned()),
        ("PATH".to_owned(), "/original".to_owned()),
    ]);
    assert!(matches(&current, &launch));
    assert!(!matches(&current[..1], &launch));
    let changed = HashMap::from([
        ("MARK".to_owned(), "".to_owned()),
        ("PATH".to_owned(), "/next".to_owned()),
    ]);
    assert!(!matches(&current, &changed));
}
