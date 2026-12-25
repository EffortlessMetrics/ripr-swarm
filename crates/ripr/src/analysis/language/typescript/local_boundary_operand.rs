//! A changed comparison that reads a local of the owner (#20482).
//!
//! `if (word.length === 0)` where `let word = ""` is filled by a loop has no
//! call argument that equals the boundary, so asking for one sends the reader
//! after a test ripr can never read. The advice then names the local and says
//! what ripr does not follow. Wording only: no class or stage changes.

use super::related_tests::is_javascript_identifier_char;
use super::{TypeScriptOwner, ts_mask_literals_and_comments};

/// The local of `owner` that an operand of `boundary` (`word.length == 1`)
/// reads. `None` for a `typeof` test, a parameter, an owner whose parameters
/// were not recorded, a name the owner does not declare with `const`, `let`
/// or `var`, and a `const` that only renames a parameter or holds a
/// number, which the boundary witness may follow.
pub(crate) fn boundary_local<'a>(boundary: &'a str, owner: &TypeScriptOwner) -> Option<&'a str> {
    if boundary.starts_with("typeof ") || owner.arity.is_none() {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let (left, right) = boundary.split_once(" == ")?;
    let code = ts_mask_literals_and_comments(source);
    [left, right]
        .into_iter()
        .filter_map(leading_identifier)
        .find(|name| {
            !owner.params.iter().any(|param| param == name)
                && declared_as_computed_local(&code, name, &owner.params)
        })
}

/// The identifier `operand` starts with: `word` in `word.length`.
fn leading_identifier(operand: &str) -> Option<&str> {
    let operand = operand.trim_start_matches(['(', '!', ' ']);
    let end = operand
        .find(|ch| !is_javascript_identifier_char(ch))
        .unwrap_or(operand.len());
    let name = &operand[..end];
    (!name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit())).then_some(name)
}

/// Whether masked `code` declares `name` with `const`, `let` or `var` and
/// gives it a value other than a renamed parameter or a number.
fn declared_as_computed_local(code: &str, name: &str, params: &[String]) -> bool {
    ["const", "let", "var"].iter().any(|keyword| {
        code.match_indices(keyword).any(|(at, _)| {
            let bounded = code[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.');
            let Some(rest) = code[at + keyword.len()..]
                .trim_start()
                .strip_prefix(name)
                .filter(|_| bounded && code[at + keyword.len()..].starts_with(char::is_whitespace))
            else {
                return false;
            };
            if rest.starts_with(is_javascript_identifier_char) {
                return false;
            }
            *keyword != "const" || !followed_initializer(rest, params)
        })
    })
}

/// Whether the text after a `const` name initializes it with a parameter or a
/// number: `= s;`, `: number = 5;`.
fn followed_initializer(rest: &str, params: &[String]) -> bool {
    let line = rest.lines().next().unwrap_or_default();
    let Some((_, value)) = line.split_once('=') else {
        return false;
    };
    let value = value.trim().trim_end_matches(';').trim_end();
    if value.replace('_', "").parse::<f64>().is_ok() {
        return true;
    }
    params.iter().any(|param| param == value)
}

/// The missing line for a boundary on `local`.
pub(crate) fn limitation(owner_name: &str, boundary: &str, local: &str) -> String {
    format!(
        "Related tests reach `{owner_name}` with a strong oracle, but the changed predicate boundary `{boundary}` reads `{local}`, which `{owner_name}` sets itself; ripr does not follow it back to a call argument, so it cannot say whether a test reaches that boundary."
    )
}

/// The next step for a boundary on `local`.
pub(crate) fn next_step(owner_name: &str, boundary: &str, local: &str) -> String {
    format!(
        "TypeScript preview advisory: `{owner_name}` sets `{local}` itself, so ripr cannot tell which input makes `{boundary}` true at the changed line. Check whether an existing test already uses such an input; if none does, add one with an exact assertion on the result. Confirm it by running the test against the old and the new code: ripr may keep reporting this change after that test is added. No repair packet is emitted."
    )
}

#[cfg(test)]
mod tests;
