//! Calls back into an owner from its own file (#19548).
//!
//! The activation rules read the strong test calls of an owner as the inputs
//! its changed line sees. That holds only while every run of the owner starts
//! at a test call. A function that calls itself, or a function of the same
//! file that the owner reaches and that mentions the owner, runs the changed
//! line with a value no test call spells:
//!
//! ```python
//! def fee(n):
//!     if n == 0:
//!         return fallback()
//!     if n > 100:
//!         return 2
//!     return 1
//!
//! def fallback():
//!     return fee(100)
//! ```
//!
//! `fee(0)` evaluates `n > 100` at `n == 100`, so a test that calls only
//! `fee(0)`, `fee(5)` and `fee(500)` still tells `>` from `>=`.
//!
//! The walk is textual and over-approximate: an edge is a whole-word mention
//! of a function's name, or of a class or enclosing function in its qualified
//! name, anywhere in the mentioning function's lines, comments and strings
//! included. It stays inside one file. Not seen: a cycle through another
//! module, and one through a lambda or an alias bound at module scope.

use super::PythonOwner;
use super::module_constants::mentions_identifier;

/// How many functions the walk visits before it stops and answers "yes".
const REENTRY_WALK_BUDGET: usize = 64;

/// Whether a function of the owner's file that the owner reaches mentions the
/// owner. The owner's own recursion is the cached
/// `term_facts.calls_own_name()`; this is the cycle through other functions.
/// False without the source: every production path passes it.
pub(super) fn reentered_through_its_file(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
) -> bool {
    let Some(source) = source else {
        return false;
    };
    let lines: Vec<&str> = source.lines().collect();
    let inside_owner = |line: usize| owner.start_line <= line && line <= owner.end_line;
    // Whether `function` mentions `name` on its own lines. A function that
    // encloses the owner (its class, an outer function) is read without the
    // owner's lines, so the owner's `def` is not a mention of itself.
    let span_mentions = |function: &PythonOwner, name: &str| {
        let encloses_owner =
            function.start_line <= owner.start_line && owner.end_line <= function.end_line;
        let own_lines = std::ptr::eq(function, owner);
        (function.start_line..=function.end_line).any(|line| {
            (own_lines || !encloses_owner || !inside_owner(line))
                && line
                    .checked_sub(1)
                    .and_then(|index| lines.get(index))
                    .is_some_and(|text| mentions_identifier(text, name))
        })
    };
    // The owner's nested functions are part of its own lines; the module
    // scope is not a function the owner can call.
    let others: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file
                && !other.is_module_owner()
                && !(owner.start_line <= other.start_line && other.end_line <= owner.end_line)
        })
        .collect();
    // Most owners are mentioned by no other function, which settles it in one
    // pass over those functions' lines.
    if !others.iter().any(|other| span_mentions(other, &owner.name)) {
        return false;
    }
    let reaches = |from: &PythonOwner, to: &PythonOwner| {
        to.qualified_name
            .split('.')
            .any(|part| !part.is_empty() && span_mentions(from, part))
    };
    let mut visited = vec![false; others.len()];
    let mut queue: Vec<&PythonOwner> = vec![owner];
    let mut walked = 0usize;
    while let Some(current) = queue.pop() {
        for (index, other) in others.iter().enumerate() {
            if visited[index] || !reaches(current, other) {
                continue;
            }
            visited[index] = true;
            walked += 1;
            if walked > REENTRY_WALK_BUDGET || span_mentions(other, &owner.name) {
                return true;
            }
            queue.push(other);
        }
    }
    false
}

/// A copy of `owner` whose facts say its file calls back into it, for the
/// one classification that found the cycle.
pub(super) fn marked_reentered(owner: &PythonOwner) -> PythonOwner {
    let mut marked = owner.clone();
    marked.term_facts = marked.term_facts.with_file_reentry();
    marked
}
