//! [ag] Select the fork source and verify that a side chat becomes a separate saved main chat.

pub mod source;
#[cfg(test)]
mod tests;

pub struct ForkReply<'a> {
    pub id: &'a str,
    pub parent_id: Option<&'a str>,
    pub user_source: bool,
    pub ephemeral: bool,
    pub attached: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Promotion {
    /// The client must leave this chat alone because it cannot establish ownership.
    WrongSource,
    /// The server created the child but retained side chat restrictions.
    Unsupported,
    Saved,
}

impl ForkReply<'_> {
    pub fn promotion(&self, source_id: &str) -> Promotion {
        if self.id == source_id || self.parent_id != Some(source_id) {
            return Promotion::WrongSource;
        }
        if !self.user_source || self.ephemeral || self.attached {
            return Promotion::Unsupported;
        }
        Promotion::Saved
    }
}
