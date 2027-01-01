use super::distinct_suffix;

#[test]
fn ag_suffix_compares_whole_components_on_matching_or_unknown_branches() {
    let paths = [("/a/repo", Some("main".into())), ("/b/myrepo", None)];
    assert_eq!(
        distinct_suffix("/b/repo/", Some("main"), &paths),
        Some("b/repo")
    );
    assert_eq!(
        distinct_suffix("/b/repo", Some("dev"), &paths),
        Some("repo")
    );
    assert_eq!(distinct_suffix(r"C:\b\repo", None, &paths), Some(r"b\repo"));
    assert_eq!(distinct_suffix("/a/repo", None, &paths), Some("repo"));
}
