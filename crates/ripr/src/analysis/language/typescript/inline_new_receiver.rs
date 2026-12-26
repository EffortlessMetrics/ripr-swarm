//! Inline `new C(...)` receivers in an asserted value (#16482).
//!
//! The predicate boundary witness reads owner calls as `name(...)` or
//! `receiver.name(...)`, where the receiver is one identifier. A method call on
//! a fresh instance (`expect(new Cart().discount(100))`) has no identifier
//! receiver, so the witness rewrites each `new C(...)` member receiver, for a
//! class binding `C` the relation already resolved, to one placeholder
//! identifier and lists that placeholder as a receiver. The method's own
//! argument list is left as written.
//!
//! The relation reads the same inline receiver shape with a factory callee in
//! place of `new C` (#18389): a method called directly on a call of a factory
//! of the owner's class (`match(1).with(...)`). That receiver is not rewritten
//! for the witness, as a local bound to a factory call is not, so it relates
//! but earns no exact boundary witness.

use std::borrow::Cow;
use std::path::Path;

use oxc_parser::Parser;
use oxc_span::SourceType;

use super::parse::parse_on_worker;

use super::classifier::balanced_close_offset;
use super::related_tests::{FactoryCallee, is_javascript_identifier_char};

/// The identifier that stands for an inline `new C(...)` receiver. `$` keeps
/// it out of reach of any name a test can bind by accident.
pub(super) const INLINE_NEW_RECEIVER: &str = "$riprNew$";

/// `observed` with every `new C(<args>).` or `new C(<args>)?.` for a
/// constructor `C` in `constructors` replaced by `INLINE_NEW_RECEIVER.`.
/// Unchanged when none occurs. A `new` that is part of a longer identifier or
/// a member name (`x.new`), a constructor named only as a prefix of a longer
/// name, unbalanced arguments, or a construction that is not followed by a
/// member access are left as written, which can only withhold a witness.
pub(super) fn rewrite_inline_new_receivers<'a>(
    observed: &'a str,
    constructors: &[String],
) -> Cow<'a, str> {
    if constructors.is_empty() || !observed.contains("new") {
        return Cow::Borrowed(observed);
    }
    let code = code_bytes(observed);
    let mut out = String::with_capacity(observed.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = observed[search..].find("new") {
        let at = search + found;
        search = at + "new".len();
        // A `new` inside a string or a comment is text, not a receiver: an
        // argument such as `"new Cart().x"` stays as written.
        if !code.get(at).copied().unwrap_or(false) {
            continue;
        }
        if let Some(end) = inline_new_receiver_end(observed, at, constructors) {
            out.push_str(&observed[copied..at]);
            out.push_str(INLINE_NEW_RECEIVER);
            out.push('.');
            copied = end;
            search = end;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(observed);
    }
    out.push_str(&observed[copied..]);
    Cow::Owned(out)
}

/// For each byte of `text`, `true` when it is code: outside a quoted string,
/// a template literal, a regex literal and a comment. A byte counts as code
/// only when both shared masks agree, the regex-aware one and the one that
/// reads every `/` as division, so a regex holding a quote (`/"/`) cannot
/// expose a string argument to the rewrite. Text a mask does not map byte
/// for byte reads as all text, which can only withhold a rewrite.
fn code_bytes(text: &str) -> Vec<bool> {
    let lexical = super::classifier::ts_mask_literals_and_comments(text);
    let division = super::classifier::ts_mask_literals_and_comments_division_only(text);
    if lexical.len() != text.len() || division.len() != text.len() {
        return vec![false; text.len()];
    }
    text.bytes()
        .zip(lexical.bytes().zip(division.bytes()))
        .map(|(byte, (left, right))| byte == left && byte == right)
        .collect()
}

/// The byte offset just past the member dot of an inline `new C(...)`
/// receiver that starts at `at`, or `None` when the text there is not one.
fn inline_new_receiver_end(observed: &str, at: usize, constructors: &[String]) -> Option<usize> {
    let starts_word = observed[..at]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.');
    if !starts_word {
        return None;
    }
    let after_new = &observed[at + "new".len()..];
    let name_text = after_new.trim_start();
    if name_text.len() == after_new.len() {
        return None;
    }
    let constructor = constructors.iter().find(|constructor| {
        name_text
            .strip_prefix(constructor.as_str())
            .is_some_and(|rest| {
                rest.chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
            })
    })?;
    let after_name =
        super::related_tests::skip_type_arguments(&name_text[constructor.len()..])?.trim_start();
    let arguments = after_name.strip_prefix('(')?;
    let close = balanced_close_offset(arguments)?;
    let rest = &arguments[close + 1..];
    let trimmed = rest.trim_start();
    let member = trimmed
        .strip_prefix("?.")
        .or_else(|| trimmed.strip_prefix('.'))?;
    Some(observed.len() - member.len())
}

/// `true` when `masked` (a test body with literals and comments masked) calls
/// `method_name` directly on a call of one of `callees`, the spellings of a
/// factory of the owner's class the relation already resolved (#18389):
/// `match(1).with(`, `match<number>(1).with(`, `shop.makeCart()?.apply(`, or
/// a chain whose `.with(` sits on a later line. This is the inline `new
/// C(...)` receiver with a factory callee in place of `new C`.
///
/// Fail-closed: a callee that is the tail of a longer identifier (`xmatch(`)
/// or a member (`obj.match(`, `obj. match(`), a callee preceded by `new`, a
/// callee extended into a longer name (`matchAll(`), unbalanced type
/// arguments or arguments, a spaced member name and any member other than
/// `method_name` called right after the factory call are no match.
///
/// `type_arguments` says whether the test file's language has type
/// arguments at all. In a JavaScript test `makeCart < limit > (other).apply(`
/// is two comparisons whose right operand calls `other.apply`, not a generic
/// factory call, so a `<` after the callee is no match there.
pub(super) fn contains_inline_factory_member_call(
    masked: &str,
    callees: &[FactoryCallee],
    method_name: &str,
    type_arguments: bool,
    mut pass_through_arguments_safe: impl FnMut(&FactoryCallee, &str) -> bool,
) -> bool {
    inline_factory_member_calls(masked, callees, method_name, type_arguments)
        .into_iter()
        .any(|(callee, args)| pass_through_arguments_safe(callee, args))
}

/// Every inline `callee(args).method(...)` receiver in `masked`, with the
/// callee fact and argument text for each occurrence. The member match is
/// syntactic only; the caller judges each argument list on its own.
pub(super) fn inline_factory_member_calls<'m, 'c>(
    masked: &'m str,
    callees: &'c [FactoryCallee],
    method_name: &str,
    type_arguments: bool,
) -> Vec<(&'c FactoryCallee, &'m str)> {
    if method_name.is_empty() || !method_name.chars().all(is_javascript_identifier_char) {
        return Vec::new();
    }
    let mut calls = Vec::new();
    for callee in callees {
        if callee.spelling.is_empty() {
            continue;
        }
        for (at, _) in masked.match_indices(callee.spelling.as_str()) {
            let Some((end, args)) =
                inline_factory_receiver_end(masked, at, &callee.spelling, type_arguments)
            else {
                continue;
            };
            if masked[end..]
                .strip_prefix(method_name)
                .is_some_and(|tail| tail.starts_with('('))
            {
                calls.push((callee, args));
            }
        }
    }
    calls
}

/// Longest type-argument list an inline factory call may carry; a longer one
/// is read as no call.
const MAX_TYPE_ARGUMENTS: usize = 1024;

/// The byte offset just past the member dot of an inline `callee<T>(...)`
/// receiver whose callee starts at `at` in `masked`, plus the factory call's
/// argument text, or `None` when the text there is not one. Without
/// `type_arguments` (a JavaScript test) a `<` after the callee is a
/// comparison, so the text is not one.
fn inline_factory_receiver_end<'a>(
    masked: &'a str,
    at: usize,
    callee: &str,
    type_arguments: bool,
) -> Option<(usize, &'a str)> {
    let before = &masked[..at];
    if before
        .chars()
        .next_back()
        .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.' || ch == '#')
    {
        return None;
    }
    let before = before.trim_end();
    if before.ends_with('.') {
        return None;
    }
    if before.strip_suffix("new").is_some_and(|head| {
        !head
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
    }) {
        return None;
    }
    let after_callee = &masked[at + callee.len()..];
    if after_callee
        .chars()
        .next()
        .is_none_or(is_javascript_identifier_char)
    {
        return None;
    }
    let mut rest = after_callee.trim_start();
    if let Some(type_argument_text) = rest.strip_prefix('<') {
        if !type_arguments {
            return None;
        }
        let close = type_arguments_close_offset(type_argument_text)?;
        // `makeCart < limit + 1 > (other)` is two comparisons in TypeScript
        // too: only text the parser reads as types is a type-argument list.
        if !is_type_argument_list(&type_argument_text[..close]) {
            return None;
        }
        rest = type_argument_text[close + 1..].trim_start();
    }
    let arguments = rest.strip_prefix('(')?;
    let close = balanced_close_offset(arguments)?;
    let trimmed = arguments[close + 1..].trim_start();
    let member = trimmed
        .strip_prefix("?.")
        .or_else(|| trimmed.strip_prefix('.'))?;
    Some((masked.len() - member.len(), &arguments[..close]))
}

/// `true` when `arguments` parses, with no error, as a type-argument list.
fn is_type_argument_list(arguments: &str) -> bool {
    let source = format!("let probe: Probe<{arguments}>;");
    parse_on_worker(
        Path::new("type_arguments.ts"),
        &source,
        |_, source, allocator| {
            let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
            !parsed.panicked && parsed.errors.is_empty()
        },
    )
    .unwrap_or(false)
}

/// The offset of the `>` that closes a type-argument list whose `<` was just
/// consumed, counting nested `<`/`>` (an arrow's `=>` is not a close) and
/// requiring every bracket opened inside to close inside. `None` when the list
/// does not close within [`MAX_TYPE_ARGUMENTS`] bytes or a bracket is
/// unbalanced.
fn type_arguments_close_offset(text: &str) -> Option<usize> {
    let mut angles = 1usize;
    let mut brackets = 0usize;
    let mut previous = '<';
    for (offset, ch) in text.char_indices() {
        if offset > MAX_TYPE_ARGUMENTS {
            return None;
        }
        match ch {
            '<' => angles += 1,
            '>' if previous != '=' => {
                angles -= 1;
                if angles == 0 {
                    return (brackets == 0).then_some(offset);
                }
            }
            '(' | '[' | '{' => brackets += 1,
            ')' | ']' | '}' => brackets = brackets.checked_sub(1)?,
            ';' if brackets == 0 => return None,
            _ => {}
        }
        previous = ch;
    }
    None
}
