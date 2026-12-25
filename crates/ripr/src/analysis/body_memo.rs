//! A few remembered answers about whole test bodies.
//!
//! Every assertion and local of a test asks the same questions about the
//! same body ("does it declare the owner's name?"), and each answer reads the
//! whole body, so the cost of a test grew with the square of its length. One
//! test is judged at a time, so a handful of entries per thread is enough.

use std::cell::RefCell;
use std::collections::VecDeque;

/// Entries kept per memo: one test body and the few names asked about it.
const MAX_ENTRIES: usize = 4;

/// The last answers of one pure function of a body and a name.
pub(crate) struct BodyMemo<T> {
    entries: RefCell<VecDeque<(String, String, T)>>,
}

impl<T: Clone> BodyMemo<T> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: RefCell::new(VecDeque::new()),
        }
    }

    /// The remembered answer for this exact body and name, or `read`'s.
    pub(crate) fn get_or_read(&self, body: &str, name: &str, read: impl FnOnce() -> T) -> T {
        let known = self
            .entries
            .borrow()
            .iter()
            .find(|(text, asked, _)| asked == name && text == body)
            .map(|(_, _, answer)| answer.clone());
        if let Some(answer) = known {
            return answer;
        }
        let answer = read();
        let mut entries = self.entries.borrow_mut();
        entries.truncate(MAX_ENTRIES - 1);
        entries.push_front((body.to_string(), name.to_string(), answer.clone()));
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn answers_are_read_once_per_body_and_name() {
        let memo = BodyMemo::new();
        let reads = Cell::new(0);
        let ask = |body: &str, name: &str| {
            memo.get_or_read(body, name, || {
                reads.set(reads.get() + 1);
                format!("{body}/{name}")
            })
        };
        assert_eq!(ask("a", "x"), "a/x");
        assert_eq!(ask("a", "x"), "a/x");
        assert_eq!(reads.get(), 1);
        // Another name or another body is another question.
        assert_eq!(ask("a", "y"), "a/y");
        assert_eq!(ask("b", "x"), "b/x");
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn the_oldest_answer_is_dropped_and_read_again() {
        let memo = BodyMemo::new();
        let reads = Cell::new(0);
        for name in ["a", "b", "c", "d", "e", "a"] {
            let answer = memo.get_or_read("body", name, || {
                reads.set(reads.get() + 1);
                name.to_string()
            });
            assert_eq!(answer, name);
        }
        assert_eq!(reads.get(), 6);
    }
}
