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

use super::super::related_tests::{
    BodyWalkEvent, declaration_line_declarators, declaration_line_local_initializer,
    declaration_scope_binds, scan_body_lexical_facts, walk_body_lexical,
};
use super::*;

/// Whether an error-payload assertion may observe the edited owner's throw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PayloadCallReach {
    Reaches,
    /// The payload's callback was read and does not call the edited owner.
    ConfirmedMiss,
    /// The callback or its binding could not be read (multiline, duplicate, …).
    Unresolved,
}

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
pub(crate) fn payload_call_reach_owner(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
    owner_aliases: &[&str],
) -> PayloadCallReach {
    let body = ts_mask_literals_and_comments(test_body);
    if !names_word(&body, owner_name) {
        return PayloadCallReach::Reaches;
    }
    let Some(raw_observed) = observed else {
        return PayloadCallReach::Unresolved;
    };
    if names_bracket_key(raw_observed, owner_name) {
        return PayloadCallReach::Reaches;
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
        return PayloadCallReach::Reaches;
    }
    let local = strip_rejection_forwarding(observed.trim());
    if is_plain_identifier(local) {
        return match local_binding_initializer(test_body, local) {
            Some(initializer) if !local_initializer_is_readable(initializer) => {
                PayloadCallReach::Unresolved
            }
            Some(initializer) if names_bracket_key(initializer, owner_name) => {
                PayloadCallReach::Reaches
            }
            Some(initializer) => {
                let masked_initializer = ts_mask_literals_and_comments(initializer);
                if names_owner(&masked_initializer) {
                    PayloadCallReach::Reaches
                } else if inline_callback_expression_masked(&masked_initializer).is_some() {
                    PayloadCallReach::ConfirmedMiss
                } else {
                    PayloadCallReach::Unresolved
                }
            }
            None => PayloadCallReach::Unresolved,
        };
    }
    match inline_callback_expression_masked(&observed) {
        Some(inline) if names_owner(inline) => PayloadCallReach::Reaches,
        Some(_) => PayloadCallReach::ConfirmedMiss,
        None => PayloadCallReach::Unresolved,
    }
}

/// Masked assertion argument when an inline arrow or `function` body was
/// available to read—including as the sole argument to `.catch(..)` or
/// `.finally(..)` on a bound promise—not an opaque reference such as
/// `helpers.run`, `this.fn`, or `fn.bind(...)`.
fn inline_callback_expression_masked(masked_observed: &str) -> Option<&str> {
    let trimmed = masked_observed.trim();
    if inspected_inline_callback_body(trimmed) {
        return Some(trimmed);
    }
    peel_promise_handler_callback(trimmed)
}

/// The inline callback argument to a trailing `.catch(` or `.finally(` call.
fn peel_promise_handler_callback(masked_observed: &str) -> Option<&str> {
    for suffix in [".catch(", ".finally("] {
        let Some(open) = masked_observed.rfind(suffix) else {
            continue;
        };
        let args_start = open + suffix.len();
        let rest = masked_observed[args_start..].trim();
        if !rest.ends_with(')') {
            continue;
        }
        let inner = rest[..rest.len() - 1].trim();
        if inner.is_empty() || inner.starts_with("...") || has_top_level_comma(inner) {
            continue;
        }
        if inspected_inline_callback_body(inner) {
            return Some(inner);
        }
    }
    None
}

/// `true` when `masked_observed` is an inline arrow or `function` expression.
fn inspected_inline_callback_body(masked_observed: &str) -> bool {
    let trimmed = masked_observed.trim();
    let after_async = trimmed
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(trimmed, str::trim_start);
    starts_with_function_keyword(after_async) || arrow_expression_separator(trimmed).is_some()
}

/// Whether `text` begins with the `function` keyword, not an identifier that
/// only starts with those letters (`functions.run`, `functionRunner.bind(x)`).
fn starts_with_function_keyword(text: &str) -> bool {
    text.strip_prefix("function")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '(' | '*')))
}

/// Byte offset of the first `=>` at bracket depth zero in `masked_observed`.
fn arrow_expression_separator(masked_observed: &str) -> Option<usize> {
    let mut depth = 0usize;
    let bytes = masked_observed.as_bytes();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        match bytes[index] as char {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && bytes[index] == b'=' && bytes[index + 1] == b'>' {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Whether a one-line declarator initializer is complete enough to read.
fn local_initializer_is_readable(initializer: &str) -> bool {
    let trimmed = initializer.trim_end();
    if trimmed.ends_with("=>") {
        return false;
    }
    let masked = ts_mask_literals_and_comments(initializer);
    let mut depth = 0usize;
    for ch in masked.chars() {
        match ch {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth == 0
}

pub(crate) fn payload_call_may_reach_owner(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
    owner_aliases: &[&str],
) -> bool {
    matches!(
        payload_call_reach_owner(test_body, observed, owner_name, owner_aliases),
        PayloadCallReach::Reaches
    )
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

struct LocalBinding<'a> {
    scope: Option<usize>,
    initializer: Option<&'a str>,
}

/// The initializer for `local` at the assertion's bare reference sites, using
/// the same scope rules as the #4117 shadow walk (#19535).
fn local_binding_initializer<'a>(body: &'a str, local: &str) -> Option<&'a str> {
    let bindings = local_bindings(body, local);
    let scan = scan_body_lexical_facts(body, local);
    if bindings.is_empty() || scan.uses.is_empty() {
        return None;
    }
    let mut resolved: Option<&str> = None;
    for use_offset in &scan.uses {
        let mut applicable = bindings
            .iter()
            .filter(|binding| {
                let scope = binding.scope.map(|index| scan.scopes[index]);
                declaration_scope_binds(scope, *use_offset)
            })
            .collect::<Vec<_>>();
        if applicable.is_empty() {
            return None;
        }
        applicable.sort_by_key(|binding| binding.scope.map(|index| scan.scopes[index].0));
        let binding = applicable.last()?;
        if applicable
            .iter()
            .filter(|candidate| candidate.scope == binding.scope)
            .count()
            > 1
        {
            return None;
        }
        let initializer = binding.initializer?;
        if let Some(previous) = resolved
            && previous != initializer
        {
            return None;
        }
        resolved = Some(initializer);
    }
    resolved
}

fn local_bindings<'a>(body: &'a str, local: &str) -> Vec<LocalBinding<'a>> {
    let mut bindings = Vec::new();
    walk_body_lexical(body, |event| {
        let BodyWalkEvent::DeclarationLine { line, scope, .. } = event else {
            return;
        };
        if !declaration_line_declarators(line)
            .iter()
            .any(|(name, _)| *name == local)
        {
            return;
        }
        bindings.push(LocalBinding {
            scope,
            initializer: declaration_line_local_initializer(line, local),
        });
    });
    bindings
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

#[cfg(test)]
mod tests;
