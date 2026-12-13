//! Calls back into an owner from its own file (#19548).
//!
//! The activation rules read the strong test calls of an owner as the inputs
//! its changed line sees. That holds only while every run of the owner starts
//! at a test call. A function that calls itself, or a function of the same
//! file that the owner reaches and that mentions the owner, can run the
//! changed line with a value no test call spells:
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
//! The reading is textual and stays inside one file.
//!
//! - The owner calls itself when its lines spell its name followed by `(`,
//!   bare or after `self.`, `cls.` or its class name. `super().name(` and a
//!   call on another receiver (`self._items.get(`) are other functions.
//! - An edge to another function is a whole-word mention of its name on the
//!   mentioning function's lines, comments and strings included. A mention of
//!   a class reaches only what building an instance runs: `__init__`,
//!   `__new__` and `__post_init__`. The name in a `def` or `class` header is
//!   not a mention, so two functions that share a name do not reach each
//!   other.
//!
//! Not seen: a cycle through another module; a lambda or an alias bound at
//! module scope, on the instance or on the class; the owner handed on as a
//! value (`apply(fee, 100)`); a method Python calls for an operator or a
//! builtin (`self + x`, `len(self)`); recursion through another object
//! (`self.left.depth()`); a decorator that calls the function again.

use super::PythonOwner;
use super::module_constants::mentions_identifier;

/// How many functions the walk visits before it stops and answers "yes".
const REENTRY_WALK_BUDGET: usize = 64;

/// What building an instance of a class runs.
const CONSTRUCTION_METHODS: &[&str] = &["__init__", "__new__", "__post_init__"];

/// `line` without the name a `def` or `class` header declares.
fn without_declared_name(line: &str) -> &str {
    let code = line.trim_start();
    let code = code.strip_prefix("async ").map_or(code, str::trim_start);
    for keyword in ["def ", "class "] {
        if let Some(rest) = code.strip_prefix(keyword) {
            let rest = rest.trim_start();
            let name_len = rest
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            return &rest[name_len..];
        }
    }
    line
}

/// Whether `line` calls `name` as the owner itself: bare, or on `self`,
/// `cls` or `class_name`.
pub(super) fn calls_owner(line: &str, name: &str, class_name: Option<&str>) -> bool {
    let line = without_declared_name(line);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    line.match_indices(name).any(|(start, _)| {
        let before = &line[..start];
        let after = &line[start + name.len()..];
        if after.chars().next().is_some_and(is_word) || !after.trim_start().starts_with('(') {
            return false;
        }
        match before.strip_suffix('.') {
            None => !before.chars().next_back().is_some_and(is_word),
            Some(receiver) => {
                let receiver_start = receiver
                    .rfind(|ch: char| !is_word(ch))
                    .map_or(0, |index| index + 1);
                let before_receiver = &receiver[..receiver_start];
                let receiver = &receiver[receiver_start..];
                !before_receiver.ends_with('.')
                    && (receiver == "self" || receiver == "cls" || Some(receiver) == class_name)
            }
        }
    })
}

/// Whether the owner can run again inside one call: it calls itself, or a
/// function of its file that it reaches mentions it. False without the
/// source.
pub(super) fn runs_again_in_its_file(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
) -> bool {
    let Some(source) = source else {
        return false;
    };
    if owner.is_module_owner() {
        return false;
    }
    let class_name = owner
        .qualified_name
        .rsplit('.')
        .nth(1)
        .filter(|_| owner.owner_kind != Some(crate::domain::OwnerKind::Function));
    let owner_lines = || {
        source
            .lines()
            .skip(owner.start_line.saturating_sub(1))
            .take(owner.end_line.saturating_sub(owner.start_line) + 1)
    };
    if owner_lines().any(|line| calls_owner(line, &owner.name, class_name)) {
        return true;
    }
    // Functions and methods of the file outside the owner's own lines. The
    // owner's nested functions are part of its lines. A function with no
    // kind is a class or the module scope, whose lines belong to the
    // functions inside it.
    let others: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.owner_kind.is_some()
                && !other.is_module_owner()
                && !(owner.start_line <= other.start_line && other.end_line <= owner.end_line)
                && other.file == owner.file
        })
        .collect();
    if others.is_empty() {
        return false;
    }
    let lines: Vec<&str> = source.lines().collect();
    let inside_owner = |line: usize| owner.start_line <= line && line <= owner.end_line;
    // Whether `function` mentions `name` on its own lines. A function that
    // encloses the owner is read without the owner's lines.
    let span_mentions = |function: &PythonOwner, name: &str| {
        let encloses_owner = !std::ptr::eq(function, owner)
            && function.start_line <= owner.start_line
            && owner.end_line <= function.end_line;
        (function.start_line..=function.end_line).any(|line| {
            !(encloses_owner && inside_owner(line))
                && line
                    .checked_sub(1)
                    .and_then(|index| lines.get(index))
                    .is_some_and(|text| mentions_identifier(without_declared_name(text), name))
        })
    };
    // Most owners are mentioned by no other function, which settles it in one
    // pass over those functions' lines.
    if !others.iter().any(|other| span_mentions(other, &owner.name)) {
        return false;
    }
    let reaches = |from: &PythonOwner, to: &PythonOwner| {
        span_mentions(from, &to.name)
            || (CONSTRUCTION_METHODS.contains(&to.name.as_str())
                && to
                    .qualified_name
                    .rsplit('.')
                    .nth(1)
                    .is_some_and(|class| span_mentions(from, class)))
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

/// A copy of `owner` marked as running again inside a call, when
/// [`runs_again_in_its_file`] says so and it is not marked yet.
pub(super) fn marked_if_run_again(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
) -> Option<PythonOwner> {
    if owner.term_facts.runs_beyond_test_calls() || !runs_again_in_its_file(owner, owners, source) {
        return None;
    }
    let mut marked = owner.clone();
    marked.term_facts = marked.term_facts.with_run_again();
    Some(marked)
}
