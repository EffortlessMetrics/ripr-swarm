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
    let mut holders = Vec::new();
    for name in free_call_names(&masked_test) {
        for body in callee_bodies(&name) {
            if body.contains(assertion) {
                holders.push((name.clone(), body));
            }
        }
    }
    let [(helper, body)] = holders.as_slice() else {
        return false;
    };
    let Some((position, count)) = parameter_position(body, helper, parameter) else {
        return false;
    };
    let calls = free_call_arguments(&masked_test, helper);
    !calls.is_empty()
        && calls.iter().all(|arguments| {
            arguments.len() == count
                && arguments
                    .get(position)
                    .is_some_and(|argument| literal_only_operand(argument.trim()))
        })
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
        && rest.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        && !matches!(rest, "self" | "true" | "false");
    identifier.then_some(rest)
}

/// Each `(start, end)` of an identifier in `masked`.
fn words(masked: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in masked.char_indices() {
        let word = ch.is_alphanumeric() || ch == '_';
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
    let after_fn = before
        .strip_suffix("fn")
        .is_some_and(|rest| !rest.ends_with(|ch: char| ch.is_alphanumeric() || ch == '_'));
    if before.ends_with(['.', ':']) || after_fn {
        return None;
    }
    let after = &masked[end..];
    let open = end + (after.len() - after.trim_start().len());
    masked[open..].starts_with('(').then_some(open)
}

/// The distinct names called as free functions in `masked`.
fn free_call_names(masked: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (start, end) in words(masked) {
        let name = &masked[start..end];
        if name.starts_with(|ch: char| ch.is_ascii_digit()) {
            continue;
        }
        if free_call_open(masked, start, end).is_some() && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}

/// The top-level arguments of every free call of `helper` in `masked`.
fn free_call_arguments(masked: &str, helper: &str) -> Vec<Vec<String>> {
    let mut calls = Vec::new();
    for (start, end) in words(masked) {
        if &masked[start..end] != helper {
            continue;
        }
        let Some(open) = free_call_open(masked, start, end) else {
            continue;
        };
        let Some(close) = matching_parenthesis(masked, open) else {
            return Vec::new();
        };
        let mut arguments: Vec<String> = split_top_level(&masked[open + 1..close])
            .into_iter()
            .map(str::to_owned)
            .collect();
        if arguments
            .last()
            .is_some_and(|argument| argument.trim().is_empty())
        {
            arguments.pop();
        }
        calls.push(arguments);
    }
    calls
}

/// The position of `parameter` in the signature of `fn helper(..)` at the
/// head of `body`, and the number of parameters, when every parameter reads `name: Type` and the body never
/// rebinds or assigns that name.
fn parameter_position(body: &str, helper: &str, parameter: &str) -> Option<(usize, usize)> {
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
    (!rebinds(&masked[close..], parameter)).then_some((position, slots.len()))
}

/// Whether `masked` binds `name` again (`let name`, `let mut name`, a `for`
/// or closure binding) or assigns it (`name = ..`, `name += ..`).
fn rebinds(masked: &str, name: &str) -> bool {
    words(masked).into_iter().any(|(start, end)| {
        if &masked[start..end] != name {
            return false;
        }
        let before = masked[..start].trim_end();
        let after = masked[end..].trim_start();
        let assigned =
            after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
        let compound = ["+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="]
            .iter()
            .any(|op| after.starts_with(op));
        assigned
            || compound
            || before.ends_with("let")
            || before.ends_with("mut")
            || before.ends_with("for")
            || before.ends_with('|')
            || before.ends_with("ref")
    })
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
