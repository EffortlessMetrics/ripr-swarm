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
use super::super::tests_extract::{byte_preserving_code_mask, identifier_writes};
use super::*;

/// Whether an error-payload assertion may observe the edited owner's throw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PayloadCallReach {
    Reaches,
    /// The payload's callback was read and does not call the edited owner.
    ConfirmedMiss,
    /// The callback or its binding could not be read (multiline, duplicate,
    /// written again), or it uses a name that may lead back to the owner.
    Unresolved,
}

/// Whether an error-payload assertion whose actual argument is `observed`
/// may observe `owner_name`'s thrown error in a test whose body is
/// `test_body`. `owner_aliases` are the test's verified import locals of
/// the owner under another name (`parse as parseHeader`,
/// `{ parse: parseHeader }`).
///
/// `Reaches` when the test body never names the owner as a whole word (the
/// owner is reached through another function or an alias, which this guard
/// does not read), or when `observed` names the owner or one of its
/// aliases (#19528: a direct call elsewhere in the test does not hide an
/// aliased call in the payload). A plain local
/// (`assert.throws(bad, ...)`) is read through its binding line in the
/// body, with or without a type annotation, also behind `.then(onFulfilled)`
/// calls that forward its rejection. A binding that continues below that
/// line still reaches when the visible part names the owner; a local written
/// again is unresolved. A string-literal member key (`lib['parse']`) names
/// the owner too.
///
/// A callback that was read without finding the owner is a confirmed miss
/// only when `is_import` holds for every free name it uses that is not a
/// global: a call through a helper the test or its file declares
/// (`const run = () => parse('')`) may still run the owner.
pub(crate) fn payload_call_reach_owner(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
    owner_aliases: &[&str],
    is_import: &dyn Fn(&str) -> bool,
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
            Some(initializer) if names_bracket_key(initializer, owner_name) => {
                PayloadCallReach::Reaches
            }
            Some(initializer) => {
                let masked_initializer = ts_mask_literals_and_comments(initializer);
                if names_owner(&masked_initializer) {
                    PayloadCallReach::Reaches
                } else if local_initializer_is_readable(&masked_initializer) {
                    read_callback_miss(&body, &masked_initializer, is_import)
                } else {
                    PayloadCallReach::Unresolved
                }
            }
            None => PayloadCallReach::Unresolved,
        };
    }
    read_callback_miss(&body, &observed, is_import)
}

/// The reading of a masked expression that does not name the owner.
fn read_callback_miss(
    masked_body: &str,
    masked: &str,
    is_import: &dyn Fn(&str) -> bool,
) -> PayloadCallReach {
    if inline_callback_expression_masked(masked).is_some()
        && uses_only_imports_and_globals(
            masked_body,
            without_replaced_promise(masked.trim()),
            is_import,
        )
    {
        PayloadCallReach::ConfirmedMiss
    } else {
        PayloadCallReach::Unresolved
    }
}

/// `masked` without the local promise whose rejection its handler replaces.
/// The asserted error of `pending.catch(() => other())` is the handler's own,
/// whatever `pending` was bound to. A `.finally(..)` handler replaces it only
/// by throwing; otherwise the rejection of `pending` passes through.
fn without_replaced_promise(masked: &str) -> &str {
    let throws = |handler: &str| {
        handler
            .split_once('{')
            .is_some_and(|(_, block)| block.trim_start().starts_with("throw "))
    };
    masked
        .find('.')
        .map(|dot| masked.split_at(dot))
        .filter(|(receiver, call)| {
            is_plain_identifier(receiver)
                && (call.starts_with(".catch(") || (call.starts_with(".finally(") && throws(call)))
        })
        .map_or(masked, |(_, call)| call)
}

/// Keywords, literals and built-in globals a callback may use without leading
/// back to a function the test or its file declares. `this` is not one.
const KNOWN_WORDS: &[&str] = &[
    "Array",
    "BigInt",
    "Boolean",
    "Buffer",
    "Date",
    "Error",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "RangeError",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URL",
    "as",
    "async",
    "await",
    "delete",
    "else",
    "false",
    "function",
    "if",
    "in",
    "instanceof",
    "new",
    "null",
    "of",
    "return",
    "throw",
    "true",
    "typeof",
    "undefined",
    "void",
];

/// Whether every free name in `masked` is a known word, or an import the test
/// body does not declare or write itself.
fn uses_only_imports_and_globals(
    masked_body: &str,
    masked: &str,
    is_import: &dyn Fn(&str) -> bool,
) -> bool {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    let mut rest_at = 0;
    while let Some(found) = masked[rest_at..].find(is_word) {
        let start = rest_at + found;
        let end = masked[start..]
            .find(|c| !is_word(c))
            .map_or(masked.len(), |length| start + length);
        rest_at = end;
        let word = &masked[start..end];
        let before = masked[..start].trim_end();
        let member = before.ends_with('.') && !before.ends_with("...");
        let object_key =
            before.ends_with(['{', ',']) && masked[end..].trim_start().starts_with(':');
        let function_name = before.ends_with("function") || before.ends_with("function*");
        if word.starts_with(|c: char| c.is_ascii_digit())
            || member
            || object_key
            || function_name
            || KNOWN_WORDS.contains(&word)
        {
            continue;
        }
        if !is_import(word) || body_binds(masked_body, word) {
            return false;
        }
    }
    true
}

/// Whether the masked test body declares or writes `name`.
fn body_binds(masked_body: &str, name: &str) -> bool {
    !local_bindings(masked_body, name).is_empty()
        || identifier_writes(masked_body)
            .iter()
            .any(|(written, _)| written == name)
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

/// Whether a masked initializer, read from its declaration line, is complete.
fn local_initializer_is_readable(masked: &str) -> bool {
    let trimmed = masked.trim();
    if trimmed.ends_with("=>") || (starts_with_function_keyword(trimmed) && !trimmed.contains('{'))
    {
        return false;
    }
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
        payload_call_reach_owner(test_body, observed, owner_name, owner_aliases, &|_| false),
        PayloadCallReach::Reaches
    )
}

/// Whether `observed` rejects with the owner's own error: it is one call of
/// the owner (`load(-1)`, `() => api.load(-1)`), or a local bound to one. Any
/// call around it, or another function that calls the owner, may replace the
/// error, so those read `false`.
pub(crate) fn payload_is_owner_call(
    test_body: &str,
    observed: Option<&str>,
    owner_name: &str,
    owner_aliases: &[&str],
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    let masked = ts_mask_literals_and_comments(observed);
    let forwarded = strip_rejection_forwarding(masked.trim());
    if is_plain_identifier(forwarded) {
        return local_binding_initializer(test_body, forwarded).is_some_and(|initializer| {
            is_owner_call(
                &ts_mask_literals_and_comments(initializer),
                owner_name,
                owner_aliases,
            )
        });
    }
    is_owner_call(forwarded, owner_name, owner_aliases)
}

/// Whether masked text is a single call of the owner, alone or as the one
/// expression of an arrow function.
fn is_owner_call(masked: &str, owner_name: &str, owner_aliases: &[&str]) -> bool {
    let mut text = masked.trim().trim_end_matches(';').trim_end();
    if let Some(body) = text.strip_suffix('}') {
        text = body.trim_end().trim_end_matches(';').trim_end();
    }
    let Some((inner, open)) = text
        .strip_suffix(')')
        .and_then(|inner| Some((inner, matching_open_paren(inner)?)))
    else {
        return false;
    };
    let callee = inner[..open].trim_end();
    let name_start = callee
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .map_or(0, |at| {
            at + callee[at..].chars().next().map_or(1, char::len_utf8)
        });
    let (before, name) = callee.split_at(name_start);
    let member = before.trim_end().ends_with('.');
    if name != owner_name && (member || !owner_aliases.contains(&name)) {
        return false;
    }
    if member {
        let receiver = before
            .trim_end()
            .strip_suffix('.')
            .map(str::trim_end)
            .map(|receiver| receiver.strip_suffix('?').unwrap_or(receiver))
            .unwrap_or_default();
        if receiver != owner_name && !owner_aliases.contains(&receiver) {
            return false;
        }
    }
    // What stands before the call: nothing, or an arrow head with an
    // optional `{`, then `await` or `return`, then the receiver.
    let before =
        before.rsplit_once("=>").map_or(
            before,
            |(head, body)| {
                if head.contains("=>") { head } else { body }
            },
        );
    let before = before.trim_start();
    let mut before = before.strip_prefix('{').unwrap_or(before).trim_start();
    for word in ["return ", "await "] {
        before = before.strip_prefix(word).unwrap_or(before).trim_start();
    }
    before
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '?' | '!'))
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
            .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .any(|token| token == word)
}

/// Whether `text` holds `word` as a whole identifier that is not a member
/// name: no `.` (or `?.`) before it, ignoring whitespace. A spread
/// (`...word`) is a bare reference.
fn names_bare_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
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
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
}

struct LocalBinding<'a> {
    /// Byte offset of the declared name in the body.
    name_start: usize,
    scope: Option<usize>,
    initializer: Option<&'a str>,
}

/// The initializer for `local` at the assertion's bare reference sites, using
/// the same scope rules as the #4117 shadow walk (#19535). `None` when the
/// body writes `local` anywhere but in a declaration, since the declared
/// value may not be the one the assertion runs.
fn local_binding_initializer<'a>(body: &'a str, local: &str) -> Option<&'a str> {
    let bindings = local_bindings(body, local);
    let code = byte_preserving_code_mask(body)?;
    if identifier_writes(&code).iter().any(|(written, at)| {
        written == local && !bindings.iter().any(|binding| binding.name_start == *at)
    }) {
        return None;
    }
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
        let BodyWalkEvent::DeclarationLine {
            line,
            line_start,
            scope,
        } = event
        else {
            return;
        };
        for (name, at) in declaration_line_declarators(line) {
            if name == local {
                bindings.push(LocalBinding {
                    name_start: line_start + at,
                    scope,
                    initializer: declaration_line_local_initializer(line, local),
                });
            }
        }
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
                observed[..start].chars().next_back().is_some_and(|c| {
                    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | ')' | ']')
                })
            })
        })
}

#[cfg(test)]
mod tests;
