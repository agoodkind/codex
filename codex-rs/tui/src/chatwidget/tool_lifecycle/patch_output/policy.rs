use codex_app_server_protocol::PatchApplyStatus;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PatchRow<Slot> {
    Update(Slot),
    Insert,
    Failure,
    Declined,
    Ignore,
}

impl<Slot> PatchRow<Slot> {
    pub(super) fn select(
        status: PatchApplyStatus,
        pending: Option<Slot>,
        changes: bool,
        output: bool,
    ) -> Self {
        match status {
            PatchApplyStatus::Completed => match pending {
                Some(slot) => Self::Update(slot),
                None if changes || output => Self::Insert,
                None => Self::Ignore,
            },
            PatchApplyStatus::Failed => Self::Failure,
            PatchApplyStatus::Declined if output => Self::Declined,
            PatchApplyStatus::InProgress | PatchApplyStatus::Declined => Self::Ignore,
        }
    }
}

#[cfg(test)]
mod tests;
