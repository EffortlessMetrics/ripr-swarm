//! #18861: the asserted collection must be one the test hands out mutably.
//!
//! The direct-collection observer compares the owner's push receiver
//! (`v` in `fn add(v: &mut Vec<u32>, x: u32) { v.push(x * 2); }`) with the
//! assertion's subject by name. A test local that merely shares the
//! parameter's name is not the owner's collection:
//!
//! ```text
//! let mut w = Vec::new();
//! add(&mut w, 2);
//! let v = vec![4];
//! assert_eq!(v, vec![4]);
//! ```
//!
//! passes whatever `add` pushes. The owner can only have written a test
//! local that the test lent mutably, so the name match counts only when the
//! test body borrows that name with `&mut` somewhere. Withholding only: a
//! body that does lend the name keeps today's reading.

use crate::analysis::extract::mask_comments_and_strings;

/// Whether `body` holds `&mut receiver` (or `&mut *receiver`) for the bare
/// name `receiver`, outside comments and string literals.
pub(in crate::analysis) fn test_lends_collection_mutably(body: &str, receiver: &str) -> bool {
    if !super::is_bare_ident(receiver) {
        return false;
    }
    let masked = mask_comments_and_strings(body);
    let ident = |character: char| character.is_alphanumeric() || character == '_';
    masked.match_indices(receiver).any(|(at, _)| {
        let name_ends = masked[at + receiver.len()..]
            .chars()
            .next()
            .is_none_or(|next| !ident(next));
        let before = masked[..at].trim_end();
        let before = before.strip_suffix('*').map_or(before, str::trim_end);
        let borrowed = before
            .strip_suffix("mut")
            .is_some_and(|head| head.trim_end().ends_with('&'));
        // `&mut receiver` needs whitespace after `mut`, so the text between
        // `mut` and the name is not part of a longer identifier.
        let separated = masked[..at]
            .chars()
            .next_back()
            .is_some_and(|previous| previous.is_whitespace() || previous == '*');
        name_ends && borrowed && separated
    })
}

#[cfg(test)]
mod tests;
