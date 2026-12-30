//! Locals of the changed function that no test can read (#23131).
//!
//! When only an operator of a condition changed, the shared-word credit falls
//! back to the words of the line. A word that only names a local of the
//! function (`size` of `if size >= 5:` after `size = len(step)`) is not
//! something an assertion reads: `size` in a test is the test's own name.

use super::blank_quoted_strings;
use crate::analysis::language::python::related_tests::text_binds_name;
use crate::analysis::language::python::static_limits::has_identifier_boundary;
use crate::analysis::language::python::{PythonOwner, significant_change_tokens};
use crate::domain::OwnerKind;

/// The words of the changed line that only name a local of its function. A
/// local whose name the function also writes as a string, a field or a keyword
/// argument (`{"size": size}`, `Row(size=size)`) can reach a test under that
/// name and is left out, and so is a `global`.
pub(in crate::analysis::language::python) fn unread_locals(
    source: &str,
    owner: &PythonOwner,
    line_text: &str,
    globals: &[String],
) -> Vec<String> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return Vec::new();
    }
    let body = source
        .lines()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
        .collect::<Vec<_>>()
        .join("\n");
    significant_change_tokens(line_text)
        .into_iter()
        .filter(|name| !globals.contains(name) && text_binds_name(&body, name))
        .filter(|name| !body.lines().any(|line| hands_out_name(line, name)))
        .collect()
}

/// Whether the line writes `name` where a test can read it: in a string, as a
/// field, or as a keyword argument. A name an f-string prints (`f"{size}"`)
/// leaves only its value there.
fn hands_out_name(line: &str, name: &str) -> bool {
    let code = blank_quoted_strings(line);
    line.match_indices(name).any(|(at, _)| {
        if !has_identifier_boundary(line, at, name.len()) {
            return false;
        }
        let before = line[..at].trim_end();
        let after = line[at + name.len()..].trim_start();
        let assigned = after.starts_with('=') && !after.starts_with("==");
        if code.get(at..at + name.len()) != Some(name) {
            return !before.ends_with('{') || assigned;
        }
        before.ends_with('.') || (before.ends_with(['(', ',']) && assigned)
    })
}

#[cfg(test)]
mod tests;
