use super::PatchApplyStatus::*;
use super::PatchRow;

#[test]
fn ag_patch_completion_prefers_the_reserved_diff_even_when_empty() {
    assert_eq!(
        PatchRow::select(Completed, Some(7), false, false),
        PatchRow::Update(7)
    );
    assert_eq!(
        PatchRow::<u8>::select(Completed, None, false, true),
        PatchRow::Insert
    );
    assert_eq!(
        PatchRow::<u8>::select(Completed, None, false, false),
        PatchRow::Ignore
    );
    assert_eq!(
        PatchRow::select(Failed, Some(7), true, false),
        PatchRow::Failure
    );
    assert_eq!(
        PatchRow::select(Declined, Some(7), true, true),
        PatchRow::Declined
    );
}
