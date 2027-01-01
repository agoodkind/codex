use super::process_id_to_prune_from_meta;

#[test]
fn pruning_prefers_exited_processes_outside_recently_used() {
    let meta = vec![
        (1, -40, false),
        (2, -30, true),
        (3, -20, false),
        (4, -19, false),
        (5, -18, false),
        (6, -17, false),
        (7, -16, false),
        (8, -15, false),
        (9, -14, false),
        (10, -13, false),
    ];

    let candidate = process_id_to_prune_from_meta(&meta);

    assert_eq!(candidate, Some(2));
}

#[test]
fn pruning_falls_back_to_lru_when_no_exited() {
    let meta = vec![
        (1, -40, false),
        (2, -30, false),
        (3, -20, false),
        (4, -19, false),
        (5, -18, false),
        (6, -17, false),
        (7, -16, false),
        (8, -15, false),
        (9, -14, false),
        (10, -13, false),
    ];

    let candidate = process_id_to_prune_from_meta(&meta);

    assert_eq!(candidate, Some(1));
}

#[test]
fn pruning_protects_recent_processes_even_if_exited() {
    let meta = vec![
        (1, -40, false),
        (2, -30, false),
        (3, -20, true),
        (4, -19, false),
        (5, -18, false),
        (6, -17, false),
        (7, -16, false),
        (8, -15, false),
        (9, -14, false),
        (10, -13, true),
    ];

    let candidate = process_id_to_prune_from_meta(&meta);

    // (10) is exited but among the last 8; we should drop the LRU outside that set.
    assert_eq!(candidate, Some(1));
}
