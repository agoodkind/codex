use super::*;
use codex_protocol::ThreadId;

#[test]
fn ag_cutoff_needs_a_file_check_without_inherited_bounds() -> ThreadStoreResult<()> {
    let end = HistoryPosition {
        thread_id: ThreadId::new(),
        end_ordinal_exclusive: 10,
        end_byte_offset: 100,
    };
    let shorter = HistoryPosition {
        end_byte_offset: 99,
        ..end
    };
    assert!(requires_file_check(5, None, end)?);
    assert!(!requires_file_check(5, Some(end), end)?);
    assert!(requires_file_check(5, Some(shorter), end).is_err());
    assert!(requires_file_check(11, None, end).is_err());
    Ok(())
}
