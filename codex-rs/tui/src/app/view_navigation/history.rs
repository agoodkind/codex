use super::*;

const MAX_VISITS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Screen(MainScreen),
    Conversation { root: ThreadKey, focused: ThreadId },
}

#[derive(Clone, Copy)]
pub(in crate::app) enum Direction {
    Back,
    Forward,
}

#[derive(Default)]
pub(in crate::app) struct Navigation {
    visits: Vec<Destination>,
    cursor: usize,
    pub(in crate::app) pending: Option<Direction>,
}

impl Navigation {
    pub(super) fn visit(&mut self, destination: Destination) {
        if self.visits.get(self.cursor) == Some(&destination) {
            return;
        }
        self.visits.truncate(self.cursor + 1);
        if self.visits.len() == MAX_VISITS {
            self.visits.remove(0);
        }
        self.cursor = self.visits.len();
        self.visits.push(destination);
    }

    pub(super) fn next(&self, direction: Direction) -> Option<(usize, Destination)> {
        let index = match direction {
            Direction::Back => self.cursor.checked_sub(1)?,
            Direction::Forward => self.cursor + 1,
        };
        self.visits.get(index).map(|visit| (index, *visit))
    }

    pub(super) fn arrive(&mut self, index: usize, reached: Destination) {
        if self.visits[index] == reached {
            self.cursor = index;
            return;
        }
        self.cursor = index.max(self.cursor);
        self.visits.insert(self.cursor, reached);
        if self.visits.len() > MAX_VISITS {
            if self.cursor < MAX_VISITS / 2 {
                self.visits.pop();
            } else {
                self.forget(/*index*/ 0);
            }
        }
    }

    pub(super) fn forget(&mut self, index: usize) {
        self.visits.remove(index);
        if index < self.cursor {
            self.cursor -= 1;
        }
    }
}
