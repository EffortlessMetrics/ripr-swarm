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

use super::super::related_tests::{BodyWalkEvent, declaration_line_declarators, walk_body_lexical};
use super::*;

/// Whether an error-payload assertion whose actual argument is `observed`
/// may observe `owner_name`'s thrown error in a test whose body is
/// `test_body`. `owner_aliases` are the test's verified import locals of
/// the owner under another name (`parse as parseHeader`,
/// `{ parse: parseHeader }`).
///
/// `true` when the test body never names the owner as a whole word (the
/// owner is reached through another function or an alias, which this guard
/// does not read), or when `observed` names the owner or one of its
/// aliases (#19528: a direct call elsewhere in the test does not hide an
/// aliased call in the payload). A plain local
/// (`assert.throws(bad, ...)`) is read through its one-line binding in the
/// body, with or without a type annotation, also behind `.then(onFulfilled)`
/// calls that forward its rejection. A string-literal member key
/// (`lib['parse']`) names the owner too. Anything else, including an
/// unread `observed`, is `false`.
pub(crate) fn payload_call_may_reach_owner(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
    owner_aliases: &[&str],
) -> bool {
    let body = ts_mask_literals_and_comments(test_body);
    if !names_word(&body, owner_name) {
        return true;
    }
    let Some(raw_observed) = observed else {
        return false;
    };
    if names_bracket_key(raw_observed, owner_name) {
        return true;
    }
    // An import alias is a local binding, so only a bare occurrence names
    // it: `other.parseHeader(...)` reads another object's member.
    let names_owner = |text: &str| {
        names_word(text, owner_name)
            || owner_aliases
                .iter()
                .any(|&alias| names_bare_word(text, alias))
    };
    let observed = ts_mask_literals_and_comments(raw_observed);
    if names_owner(&observed) {
        return true;
    }
    let local = strip_rejection_forwarding(observed.trim());
    is_plain_identifier(local) && binding_line(&body, local).is_some_and(names_owner)
}

/// `observed` without trailing calls that settle with the receiver's
/// rejection unchanged (#19528): `.then(onFulfilled)` with exactly one
/// argument that is not a spread. `pending.then(v => v)` rejects with
/// `pending`'s error. `.then(a, b)`, `.then(...handlers)` and `.catch(..)`
/// can handle the rejection and replace it, and a `.finally(..)` callback
/// can throw or reject in its place, so they stay as they are and the local
/// is not read.
fn strip_rejection_forwarding(observed: &str) -> &str {
    let mut rest = observed.trim();
    while let Some(inner) = rest.strip_suffix(')') {
        let Some(open) = matching_open_paren(inner) else {
            break;
        };
        let arguments = &inner[open + 1..];
        let callee = inner[..open].trim_end();
        let receiver = if let Some(receiver) = callee.strip_suffix(".then") {
            let argument = arguments.trim();
            if argument.is_empty() || argument.starts_with("...") || has_top_level_comma(argument) {
                break;
            }
            receiver
        } else {
            break;
        };
        rest = receiver.trim_end();
    }
    rest
}

/// The byte offset of the `(` that the closing `)` just after `text`
/// matches, reading `text` backwards. `None` when it is unbalanced.
fn matching_open_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth == 0 => return (c == '(').then_some(at),
            '(' | '[' | '{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Whether `arguments` holds a comma outside any bracket.
fn has_top_level_comma(arguments: &str) -> bool {
    let mut depth = 0usize;
    arguments.chars().any(|c| match c {
        '(' | '[' | '{' => {
            depth += 1;
            false
        }
        ')' | ']' | '}' => {
            depth = depth.saturating_sub(1);
            false
        }
        ',' => depth == 0,
        _ => false,
    })
}

/// Whether `text` holds `word` as a whole identifier.
fn names_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .any(|token| token == word)
}

/// Whether `text` holds `word` as a whole identifier that is not a member
/// name: no `.` (or `?.`) before it, ignoring whitespace. A spread
/// (`...word`) is a bare reference.
fn names_bare_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    !word.is_empty()
        && text.match_indices(word).any(|(start, _)| {
            let end = start + word.len();
            let before = &text[..start];
            let whole = !before.chars().next_back().is_some_and(is_word)
                && !text[end..].chars().next().is_some_and(is_word);
            let before = before.trim_end();
            whole && (!before.ends_with('.') || before.ends_with("..."))
        })
}

fn is_plain_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// The text after `=` of the one statement-position `const` / `let` / `var`
/// line that binds `local` in `body`, or the one `function local(` line.
/// `None` when there is no such binding or more than one. Uses the same
/// statement-position declaration walk as related-test shadowing, so a
/// binding on the callback's opening line (`() => { const bad = ...`) is
/// read too (#19535).
fn binding_line<'a>(body: &'a str, local: &str) -> Option<&'a str> {
    let mut found = None;
    walk_body_lexical(body, |event| {
        let BodyWalkEvent::DeclarationLine { line, .. } = event else {
            return;
        };
        let Some(initializer) = binding_initializer_on_declaration_line(line, local) else {
            return;
        };
        if found.is_some() {
            found = Some(None);
            return;
        }
        found = Some(Some(initializer));
    });
    match found {
        Some(Some(initializer)) => Some(initializer),
        _ => None,
    }
}

/// Initializer text for `local` on one declaration line.
fn binding_initializer_on_declaration_line<'a>(line: &'a str, local: &str) -> Option<&'a str> {
    if let Some(rest) = line.strip_prefix("function ") {
        let rest = rest.trim_start().strip_prefix(local)?;
        return rest.trim_start().starts_with('(').then_some(rest);
    }
    if !declaration_line_declarators(line)
        .iter()
        .any(|(name, _)| *name == local)
    {
        return None;
    }
    if let Some(rest) = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| line.strip_prefix(keyword))
    {
        let rest = rest.trim_start().strip_prefix(local)?.trim_start();
        if let Some(annotated) = rest.strip_prefix(':') {
            return initializer_after_annotation(annotated);
        }
        let rest = rest.strip_prefix('=')?;
        return (!rest.starts_with('=')).then_some(rest);
    }
    None
}

/// Whether `observed` selects `word` through a string-literal member key
/// (`lib['parse'](...)`, `lib["parse"]`, `` lib[`parse`] ``). The literal
/// masker hides such a key, though it names the called member.
fn names_bracket_key(observed: &str, word: &str) -> bool {
    !word.is_empty()
        && ['\'', '"', '`'].iter().any(|quote| {
            let key = format!("[{quote}{word}{quote}]");
            observed.match_indices(&key).any(|(start, _)| {
                // A member access follows a receiver (`lib[...]`, `f()[...]`),
                // not an operator or `(`: `other(['parse'])` is data.
                observed[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | ')' | ']'))
            })
        })
}

/// The initializer after a type annotation (`bad: () => void = () => ...`):
/// the text after the first assignment `=` of `annotated`, skipping `=>`,
/// `==` and comparison operators. `None` when there is none.
fn initializer_after_annotation(annotated: &str) -> Option<&str> {
    let bytes = annotated.as_bytes();
    bytes.iter().enumerate().find_map(|(index, byte)| {
        let previous = index.checked_sub(1).map(|at| bytes[at]);
        let next = bytes.get(index + 1).copied();
        (*byte == b'='
            && !matches!(next, Some(b'>' | b'='))
            && !matches!(previous, Some(b'=' | b'!' | b'<' | b'>')))
        .then(|| &annotated[index + 1..])
    })
}

#[cfg(test)]
mod tests;
