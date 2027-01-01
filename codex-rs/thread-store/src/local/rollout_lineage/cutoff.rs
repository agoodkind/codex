use super::ThreadStoreResult;
use super::malformed_lineage;
use codex_protocol::protocol::HistoryPosition;

pub(super) fn requires_file_check(
    start_ordinal: u64,
    inherited: Option<HistoryPosition>,
    end: HistoryPosition,
) -> ThreadStoreResult<bool> {
    if end.end_ordinal_exclusive < start_ordinal {
        return Err(malformed_lineage(
            end.thread_id,
            "fork boundary is outside inherited source history",
        ));
    }
    let Some(inherited) = inherited else {
        return Ok(true);
    };
    if end.end_byte_offset > inherited.end_byte_offset
        || end.end_ordinal_exclusive > inherited.end_ordinal_exclusive
    {
        return Err(malformed_lineage(
            end.thread_id,
            "fork boundary exceeds inherited source history",
        ));
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
