//! #20007: a same-file helper's expected side taken from a helper argument.
//!
//! #19658 withholds a wrapped field comparison inside a same-file test helper
//! when the expected side is not built from literals, because a name there may
//! be a call or local that ran the owner. A helper parameter is such a name:
//!
//! ```text
//! fn check(b: &Bag, want: &[u32]) {
//!     assert_eq!(format!("{:?}", b.items), format!("{:?}", want));
//! }
//! #[test]
//! fn t() { let c = make_bag(21); check(&c, &[21]); }
//! ```
//!
//! When every call of that helper in the test passes literals at the
//! parameter's position, the expected side holds only literals, as the
//! in-test form `format!("{:?}", vec![21])` does. This module reads that, and
//! only lifts the #19658 withhold: the plain verdict still decides the rest.
//! Anything it cannot read (a helper with two bodies, a parameter it cannot
//! place, a rebinding of the parameter, a non-literal argument) keeps the
//! withhold.

use super::{literal_only_operand, mask_comments_and_strings, matching_parenthesis};
use crate::analysis::body_memo::BodyMemo;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Whether `operand` is a parameter of the one same-file helper that holds
/// `assertion` and that the test body calls, and every call of that helper in
/// `test_body` passes literals alone at that parameter's position.
pub(super) fn helper_parameter_bound_to_literals(
    operand: &str,
    assertion: &str,
    test_body: &str,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> bool {
    let Some(parameter) = bare_identifier(operand) else {
        return false;
    };
    let assertion = assertion.trim();
    if assertion.is_empty() {
        return false;
    }
    let masked_test = mask_comments_and_strings(test_body);
    // The masked text keeps every byte offset, so a span found there slices
    // the original argument (a masked `"case"` is not an empty slot).
    if masked_test.len() != test_body.len() {
        return false;
    }
    let mut holders = Vec::new();
    for name in free_call_names(&masked_test).iter() {
        let bodies = callee_bodies(name);
        if bodies.iter().any(|body| body.contains(assertion)) {
            holders.push((name.clone(), bodies));
        }
    }
    // One helper holds the assertion, under a name with one body: a second
    // body may be the function the call runs.
    let [(helper, bodies)] = holders.as_slice() else {
        return false;
    };
    let [body] = bodies.as_slice() else {
        return false;
    };
    let Some((position, count)) = parameter_position(body, assertion, helper, parameter) else {
        return false;
    };
    let Some(calls) = free_call_arguments(test_body, &masked_test, helper) else {
        return false;
    };
    !calls.is_empty()
        && calls.iter().all(|arguments| {
            arguments.len() == count
                && arguments
                    .get(position)
                    .is_some_and(|argument| literal_only_operand(argument.trim()))
        })
}

/// A same-file helper's body text and, for every parameter, the argument
/// every call in a test passes at that parameter's position.
pub(super) type HelperParameters = (String, Vec<(String, Vec<String>)>);

/// The one same-file helper that holds `assertion` and that `test_body`
/// calls, as [`HelperParameters`]. `None` when there is not exactly one
/// such helper with one body, when a parameter cannot be placed or is
/// named outside the assertion, or when a call has a different arity
/// (#20024).
pub(super) fn same_file_helper_parameters(
    assertion: &str,
    test_body: &str,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> Option<HelperParameters> {
    let assertion = assertion.trim();
    if assertion.is_empty() {
        return None;
    }
    let masked_test = mask_comments_and_strings(test_body);
    if masked_test.len() != test_body.len() {
        return None;
    }
    let mut holders = Vec::new();
    for name in free_call_names(&masked_test).iter() {
        let bodies = callee_bodies(name);
        if bodies.iter().any(|body| body.contains(assertion)) {
            holders.push((name.clone(), bodies));
        }
    }
    let [(helper, bodies)] = holders.as_slice() else {
        return None;
    };
    let [body] = bodies.as_slice() else {
        return None;
    };
    let masked = mask_comments_and_strings(body);
    let signature = format!("fn {helper}");
    let at = masked.find(&signature)? + signature.len();
    let open = at + masked[at..].find('(')?;
    if !masked[at..open].trim().is_empty() && !masked[at..open].trim().starts_with('<') {
        return None;
    }
    let close = matching_parenthesis(&masked, open)?;
    let mut slots = split_top_level(&masked[open + 1..close]);
    if slots.last().is_some_and(|slot| slot.trim().is_empty()) {
        slots.pop();
    }
    let calls = free_call_arguments(test_body, &masked_test, helper)?;
    if calls.is_empty() {
        return None;
    }
    let mut parameters = Vec::with_capacity(slots.len());
    for slot in &slots {
        let (pattern, _) = slot.split_once(':')?;
        let pattern = pattern.trim();
        let name = pattern.strip_prefix("mut ").map_or(pattern, str::trim);
        if bare_identifier(name) != Some(name) {
            return None;
        }
        let (position, count) = parameter_position(body, assertion, helper, name)?;
        let arguments = calls
            .iter()
            .map(|arguments| {
                (arguments.len() == count)
                    .then(|| arguments.get(position).cloned())
                    .flatten()
            })
            .collect::<Option<Vec<_>>>()?;
        parameters.push((name.to_string(), arguments));
    }
    Some((body.clone(), parameters))
}

/// The identifier `operand` names, after leading `&`, `*` and `mut`.
fn bare_identifier(operand: &str) -> Option<&str> {
    let mut rest = operand.trim();
    loop {
        let next = rest.trim_start_matches(['&', '*']).trim_start();
        let next = next.strip_prefix("mut ").map_or(next, str::trim_start);
        if next == rest {
            break;
        }
        rest = next;
    }
    let identifier = !rest.is_empty()
        && !rest.starts_with(|ch: char| ch.is_ascii_digit())
        && rest
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && !matches!(rest, "self" | "true" | "false");
    identifier.then_some(rest)
}

/// Each `(start, end)` of an identifier in `masked`.
fn words(masked: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in masked.char_indices() {
        let word = crate::analysis::is_name_letter(ch) || ch == '_';
        match (word, start) {
            (true, None) => start = Some(index),
            (false, Some(begin)) => {
                out.push((begin, index));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        out.push((begin, masked.len()));
    }
    out
}

/// The `(` opening the free call at word `(start, end)` of `masked`, when the
/// word is called as a single-segment function (`check(..)`, not
/// `x.check(..)`, `m::check(..)`, `check!(..)` or `fn check(..)`).
fn free_call_open(masked: &str, start: usize, end: usize) -> Option<usize> {
    let before = masked[..start].trim_end();
    let after_fn = before.strip_suffix("fn").is_some_and(|rest| {
        !rest.ends_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
    });
    if before.ends_with(['.', ':']) || after_fn {
        return None;
    }
    let after = &masked[end..];
    let open = end + (after.len() - after.trim_start().len());
    masked[open..].starts_with('(').then_some(open)
}

/// The distinct names called as free functions in `masked`.
fn free_call_names(masked: &str) -> Rc<[String]> {
    thread_local! {
        static NAMES: BodyMemo<Rc<[String]>> = const { BodyMemo::new() };
    }
    NAMES.with(|memo| memo.get_or_read(masked, "", || read_free_call_names(masked).into()))
}

fn read_free_call_names(masked: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    for (start, end) in words(masked) {
        let name = &masked[start..end];
        if name.starts_with(|ch: char| ch.is_ascii_digit()) {
            continue;
        }
        if free_call_open(masked, start, end).is_some() && seen.insert(name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// The top-level arguments of every free call of `helper` in `body`, read
/// from the original text at the spans found in `masked`. `None` when the
/// name appears in any other form (`self::check(..)`, `check::<T>(..)`,
/// `let f = check;`, `x.check(..)`): such a use may pass other arguments.
fn free_call_arguments(body: &str, masked: &str, helper: &str) -> Option<Vec<Vec<String>>> {
    let mut calls = Vec::new();
    for (start, end) in words(masked) {
        if &masked[start..end] != helper {
            continue;
        }
        let open = free_call_open(masked, start, end)?;
        let close = matching_parenthesis(masked, open)?;
        let mut arguments: Vec<String> = split_top_level_spans(masked, open + 1, close)
            .into_iter()
            .map(|(from, to)| body.get(from..to).unwrap_or_default().to_owned())
            .collect();
        if arguments
            .last()
            .is_some_and(|argument| argument.trim().is_empty())
        {
            arguments.pop();
        }
        calls.push(arguments);
    }
    Some(calls)
}

/// The position of `parameter` in the signature of `fn helper(..)` at the
/// head of `body`, and the number of parameters, when every parameter reads
/// `name: Type` and the body names the parameter only in `assertion`.
fn parameter_position(
    body: &str,
    assertion: &str,
    helper: &str,
    parameter: &str,
) -> Option<(usize, usize)> {
    let masked = mask_comments_and_strings(body);
    let signature = format!("fn {helper}");
    let at = masked.find(&signature)? + signature.len();
    let open = at + masked[at..].find('(')?;
    if !masked[at..open].trim().is_empty() && !masked[at..open].trim().starts_with('<') {
        return None;
    }
    let close = matching_parenthesis(&masked, open)?;
    let mut slots = split_top_level(&masked[open + 1..close]);
    if slots.last().is_some_and(|slot| slot.trim().is_empty()) {
        slots.pop();
    }
    let mut position = None;
    for (index, slot) in slots.iter().enumerate() {
        let (pattern, _) = slot.split_once(':')?;
        let pattern = pattern.trim();
        let name = pattern.strip_prefix("mut ").map_or(pattern, str::trim);
        if name == parameter {
            position = Some(index);
        }
    }
    let position = position?;
    (!used_outside_assertion(&masked[close..], assertion, parameter))
        .then_some((position, slots.len()))
}

/// Whether `name` appears in the helper body `masked` anywhere outside the
/// assertion. Any other use (`let want = ..`, `if let Some(want) = ..`, a
/// `match` arm, a closure parameter, `want.push(..)`, an assignment) may bind
/// or change the value the assertion reads, so only a parameter the body
/// names in the assertion alone is read.
fn used_outside_assertion(masked: &str, assertion: &str, name: &str) -> bool {
    let count = |text: &str| {
        words(text)
            .into_iter()
            .filter(|(start, end)| &text[*start..*end] == name)
            .count()
    };
    count(masked) > count(&mask_comments_and_strings(assertion))
}

/// The comma-separated depth-0 slices of `items`, counting `<..>` as well as
/// brackets, so `HashMap<K, V>` stays one slot.
fn split_top_level(items: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut previous = ' ';
    for (index, ch) in items.char_indices() {
        match ch {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '>' if previous != '-' && previous != '=' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&items[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        previous = ch;
    }
    out.push(&items[start..]);
    out
}

/// The byte spans of the depth-0 comma-separated slices of
/// `masked[from..to]`, with the same depth rules as [`split_top_level`].
fn split_top_level_spans(masked: &str, from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = from;
    for slot in split_top_level(&masked[from..to]) {
        let end = start + slot.len();
        spans.push((start, end));
        start = end + 1;
    }
    spans
}
