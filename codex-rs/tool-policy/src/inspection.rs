//! [ag] Bound file inspection independently of the filesystem and sandbox.

const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_RESULT_BYTES: usize = 32 * 1024;
const MAX_SEARCH_BYTES: u64 = 8 * MAX_FILE_BYTES;

#[derive(Debug)]
pub struct SearchBudget {
    remaining: u64,
}

impl Default for SearchBudget {
    fn default() -> Self {
        Self {
            remaining: MAX_SEARCH_BYTES,
        }
    }
}

impl SearchBudget {
    pub fn admit(&mut self, regular: bool, bytes: u64) -> bool {
        if !regular || bytes > MAX_FILE_BYTES || bytes > self.remaining {
            return false;
        }
        self.remaining -= bytes;
        true
    }
}

pub fn valid_literal(query: &str) -> bool {
    !query.is_empty()
}

pub fn limit_output(text: &mut String) {
    if text.len() > MAX_RESULT_BYTES {
        text.truncate(text.floor_char_boundary(MAX_RESULT_BYTES));
        text.push_str("\nOutput truncated. Narrow the search or delegate the full review.");
    }
}
