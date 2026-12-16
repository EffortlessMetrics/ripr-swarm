//! RIPR-SPEC-0243 rule 4 (#18869): an error payload observes the owner only
//! through the call it wraps.
//!
//! A test can relate to the owner through one assertion
//! (`assert.strictEqual(parse('Text/HTML'), 'text/html')`) and pin an error
//! message in another that runs a different function
//! (`assert.throws(() => parseStrict(''), { message: 'invalid media type' })`).
//! The pinned message then says nothing about the owner's changed throw
//! line. When the test body names the owner, the payload's thrown callback
//! (or rejected promise) must name it too; otherwise the payload reads
//! `broad_error` / weak for this change.

use super::*;

/// Whether an error-payload assertion whose actual argument is `observed`
/// may observe `owner_name`'s thrown error in a test whose body is
/// `test_body`.
///
/// `true` when the test body never names the owner as a whole word (the
/// owner is reached through another function or an alias, which this guard
/// does not read), or when `observed` names the owner. A plain local
/// (`assert.throws(bad, ...)`) is read through its one-line binding in the
/// body. Anything else, including an unread `observed`, is `false`.
pub(crate) fn payload_call_may_reach_owner(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
) -> bool {
    let body = ts_mask_literals_and_comments(test_body);
    if !names_word(&body, owner_name) {
        return true;
    }
    let Some(observed) = observed.map(ts_mask_literals_and_comments) else {
        return false;
    };
    if names_word(&observed, owner_name) {
        return true;
    }
    let local = observed.trim();
    is_plain_identifier(local)
        && binding_line(&body, local).is_some_and(|line| names_word(line, owner_name))
}

/// Whether `text` holds `word` as a whole identifier.
fn names_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .any(|token| token == word)
}

fn is_plain_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// The text after `=` of the one `const` / `let` / `var` line that binds
/// `local` in `body`, or the one `function local(` line. `None` when there
/// is no such line or more than one.
fn binding_line<'a>(body: &'a str, local: &str) -> Option<&'a str> {
    let mut found = body.lines().filter_map(|line| {
        let line = line.trim();
        if let Some(rest) = ["const ", "let ", "var "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))
        {
            let rest = rest.trim_start().strip_prefix(local)?;
            let rest = rest.trim_start().strip_prefix('=')?;
            return (!rest.starts_with('=')).then_some(rest);
        }
        let rest = line
            .strip_prefix("function ")?
            .trim_start()
            .strip_prefix(local)?;
        rest.trim_start().starts_with('(').then_some(rest)
    });
    let line = found.next()?;
    found.next().is_none().then_some(line)
}

#[cfg(test)]
mod tests;
