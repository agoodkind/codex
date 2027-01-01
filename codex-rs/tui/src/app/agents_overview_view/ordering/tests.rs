use super::*;

#[test]
fn ag_duplicate_active_pins_keep_their_first_rank_and_only_current_archives_override_it() {
    let [first, restored, archived] = std::array::from_fn(|_| ThreadId::new());
    let ranks = pin_ranks(
        [first, restored, first, archived].into_iter(),
        &[archived, first],
        &HashSet::from([archived]),
    );
    assert_eq!(ranks[&first], 0);
    assert_eq!(ranks[&restored], 1);
    assert_eq!(ranks[&archived], 0);
}
