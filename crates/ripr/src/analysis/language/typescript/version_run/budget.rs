//! The work one reading may do: one amount for both versions and every
//! assertion together, and one for every probe input.
//!
//! Everything that costs time or memory in proportion to its input spends
//! from here: a step of the code, an item copied, a character built, a step of
//! a regular expression, a value compared. A spent budget stays spent, so
//! whatever the code does next ends as well, and the caller keeps its verdict.
//! Bounding the total bounds the memory too: a list that doubles in a loop
//! pays for every copy.

use std::cell::Cell;

/// One step, one item or [`LETTERS`] characters each cost 1.
const WORK: usize = 1_000_000;
/// For the probe inputs, up to 1,500 calls of each version.
const PROBE_WORK: usize = 4_000_000;
const LETTERS: usize = 16;
/// Arrays and objects inside one another. Dropping, comparing and printing a
/// value recurse this deep.
pub(super) const DEPTH: usize = 64;

thread_local! {
    /// The reading runs on one parse worker from start to end.
    static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Gives the reading that starts on this thread its whole budget.
pub(super) fn start() {
    LEFT.set(Some(WORK));
}

/// What is left for the probe inputs; nothing when the tests spent it all.
pub(super) fn start_probes() {
    if is_left() {
        LEFT.set(Some(PROBE_WORK));
    }
}

/// `None` once the reading has done more than it may.
pub(super) fn spend(work: usize) -> Option<()> {
    let left = LEFT.get().and_then(|left| left.checked_sub(work));
    LEFT.set(left);
    left.map(|_| ())
}

pub(super) fn spend_letters(letters: usize) -> Option<()> {
    spend(letters / LETTERS)
}

/// A search by name among `members`, which are kept in a list.
pub(super) fn spend_names(members: usize) -> Option<()> {
    spend(1 + members / 4)
}

/// Whether the reading could do all it asked for. A comparison that ran out
/// has no answer, so the caller asks this before it uses one.
pub(super) fn is_left() -> bool {
    LEFT.get().is_some()
}
