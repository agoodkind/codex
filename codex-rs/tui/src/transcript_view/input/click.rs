use crate::text_selection::MULTI_CLICK_INTERVAL;
use std::time::Instant;

pub(in crate::transcript_view) fn detail_deadline(
    last: Option<(Instant, u16, u16, u8)>,
    stationary: bool,
    same_target: impl FnOnce() -> bool,
) -> Option<Instant> {
    let (pressed, _, _, 1) = last? else {
        return None;
    };
    (stationary && same_target()).then(|| pressed + MULTI_CLICK_INTERVAL)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Press {
    Activate,
    Select,
    Ignore,
}

impl Press {
    pub(super) fn classify(
        clicks: u8,
        interactive: bool,
        unmodified: bool,
        row_end: bool,
        table_padding: impl FnOnce() -> bool,
    ) -> Self {
        if clicks >= 2 && row_end && !(clicks == 3 && table_padding()) {
            Self::Ignore
        } else if interactive && clicks == 1 && unmodified {
            Self::Activate
        } else {
            Self::Select
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Release<Link> {
    Open(Link),
    Detail,
    Selection,
}

impl<Link: PartialEq> Release<Link> {
    pub(super) fn resolve(
        interactive: bool,
        unmodified: bool,
        pressed: Option<Link>,
        current: impl FnOnce() -> Option<Link>,
    ) -> Self {
        if !interactive || !unmodified {
            return Self::Selection;
        }
        if let Some(link) = pressed.filter(|link| current().as_ref() == Some(link)) {
            return Self::Open(link);
        }
        Self::Detail
    }
}

#[cfg(test)]
mod tests;
