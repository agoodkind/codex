use super::*;

#[test]
fn ag_default_base_prefers_origin_head_over_other_refs() -> Result<()> {
    let refs = b"refs/heads/main \nrefs/remotes/alpha/HEAD refs/remotes/alpha/main\nrefs/remotes/origin/HEAD refs/remotes/origin/own\r\n";
    assert_eq!(default_base(refs)?, "refs/remotes/origin/own");
    Ok(())
}
