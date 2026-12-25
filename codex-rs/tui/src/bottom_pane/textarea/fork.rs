//! [ag] Fork additions to `textarea`.

use super::*;

impl TextArea {
    /// Return whether the cursor is on the first displayed row, including wrapped rows.
    pub(crate) fn cursor_on_first_line(&self) -> bool {
        if let Some(cache) = self.wrap_cache.borrow().as_ref()
            && let Some((row, _)) = wrapping::cursor_position(self, &cache.lines, cache.width)
        {
            return row == 0;
        }
        !self.text[..self.cursor_pos].contains('\n')
    }
}
