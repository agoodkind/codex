use super::*;
use codex_protocol::protocol::SubAgentSource;

#[test]
fn ag_only_a_loaded_root_in_the_child_tree_blocks_eviction() {
    let child = SessionSource::SubAgent(SubAgentSource::Review);
    let root = SessionSource::Cli;
    let loaded = [(1, &child), (2, &root)];
    assert!(!has_loaded_root(1, loaded.into_iter()));
    assert!(has_loaded_root(2, loaded.into_iter()));
}

#[test]
fn ag_failed_resume_preserves_stores_until_that_child_starts() {
    let child = ThreadId::new();
    let sibling = ThreadId::new();
    let mut stores = RetainedStores::default();
    stores.retain(HashMap::from([(child, vec![1]), (sibling, vec![2])]));
    stores.retain(HashMap::from([(child, vec![3])]));
    assert!(!stores.acknowledges(child, &[1]));
    assert!(stores.acknowledges(child, &[3]));

    let (_failed, first) = stores.begin_resume(child);
    assert_eq!(first, Some(vec![3]));
    let (retry, second) = stores.begin_resume(child);
    assert_eq!(second, first);
    stores.finish_resume(retry);
    assert_eq!(stores.snapshot(), HashMap::from([(sibling, vec![2])]));
}
