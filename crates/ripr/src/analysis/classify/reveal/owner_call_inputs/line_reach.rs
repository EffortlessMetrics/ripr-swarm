//! #21840: whether a call of the owner has to run its changed line, and
//! whether an assertion shows that one did.

use super::{Callee, close_after, input_ranges, is_word, skip_space};
use crate::analysis::extract::mask_comments_and_strings;

/// What a result of the owner says about its changed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum LineReach {
    /// Every call that returns ran the line.
    Always,
    /// Every other exit gives `None` or `Err`, so a `Some` or `Ok` result
    /// ran the line.
    UnlessEmpty,
    /// A call may return any value without running the line.
    Unknown,
}

/// Macros of the standard library that hand control back to the next line,
/// or end the test.
pub(in crate::analysis) const PLAIN_MACROS: [&str; 16] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "panic",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
];

/// How a call of the function with source `body` reaches its line `offset`
/// (0 is the line of `fn`). An exit below the line counts too: it returns a
/// value the line has no part in.
pub(in crate::analysis) fn line_reach(body: &str, offset: usize) -> LineReach {
    let masked = mask_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return LineReach::Unknown;
    };
    let Some(line) = masked.split_inclusive('\n').nth(offset) else {
        return LineReach::Unknown;
    };
    let line_start: usize = masked
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let line_end = line_start + line.len();
    let start = line_start.max(open + 1);
    if start >= line_end {
        return LineReach::Unknown;
    }
    let returns_empty_or_filled = masked[..open].rsplit_once("->").is_some_and(|(_, to)| {
        let to = to.trim_start();
        to.starts_with("Option<") || to.starts_with("Result<")
    });
    let changed = masked[start..line_end].trim();
    if changed.contains("&&") || changed.contains(" || ") || changed.starts_with("|| ") {
        return LineReach::Unknown;
    }
    let mut empty_exit = false;
    // A closure may never be called. An `Option` or `Result` owner then
    // returns an empty value; the value of any other owner is not known to
    // differ, and names in its inputs keep confirming.
    let mut in_closure = changed.contains('|');
    for head in enclosing_block_heads(&masked, open, start) {
        if head.trim_end().ends_with('|') {
            in_closure = true;
        } else if words(head).any(|(_, word)| is_branch(word)) || head.contains("=>") {
            return LineReach::Unknown;
        }
    }
    empty_exit |= in_closure && returns_empty_or_filled;
    empty_exit |= masked[open..].contains('?');
    let own_return = changed
        .starts_with("return")
        .then(|| start + masked[start..].len() - masked[start..].trim_start().len());
    for (at, word) in words(&masked[open..]).map(|(at, word)| (at + open, word)) {
        let after = &masked[at + word.len()..];
        if is_branch(word) && at >= start {
            return LineReach::Unknown;
        }
        if word == "return" && own_return != Some(at) {
            let value = after.trim_start();
            let none = value
                .strip_prefix("None")
                .is_some_and(|rest| !rest.bytes().next().is_some_and(is_word));
            if !none && !value.starts_with("Err(") {
                return LineReach::Unknown;
            }
            empty_exit = true;
        }
        if after.starts_with('!') && !after.starts_with("!=") && !PLAIN_MACROS.contains(&word) {
            return LineReach::Unknown;
        }
    }
    if empty_exit {
        LineReach::UnlessEmpty
    } else {
        LineReach::Always
    }
}

fn is_branch(word: &str) -> bool {
    matches!(word, "if" | "match" | "else" | "while" | "for" | "loop")
}

/// The words of `masked` and where they start.
fn words(masked: &str) -> impl Iterator<Item = (usize, &str)> {
    let start = masked.as_ptr() as usize;
    masked
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .map(move |word| (word.as_ptr() as usize - start, word))
}

/// The text before each `{` between the owner's own at `open` and `at` that
/// is still open there, back to the statement it belongs to.
fn enclosing_block_heads(masked: &str, open: usize, at: usize) -> Vec<&str> {
    let mut heads = Vec::new();
    let mut from = open + 1;
    for (index, byte) in masked.bytes().enumerate().take(at).skip(open + 1) {
        match byte {
            b'{' => {
                heads.push(&masked[from..index]);
                from = index + 1;
            }
            b'}' => {
                heads.pop();
                from = index + 1;
            }
            b';' => from = index + 1,
            _ => {}
        }
    }
    heads
}

/// Whether the assertion `text`, which compares `operands`, can hold only
/// when a call of `owner` gave `Some` or `Ok`: it unwraps the result, or
/// expects a `Some(..)` or `Ok(..)` of it.
pub(in crate::analysis::classify) fn shows_a_filled_result(
    text: &str,
    operands: Option<[&str; 2]>,
    owner: Callee<'_>,
) -> bool {
    let masked = mask_comments_and_strings(text);
    if owner_results(&masked, owner).any(|(_, end)| chain_end(&masked, end).is_none()) {
        return true;
    }
    if masked.contains("assert_ne!") {
        return false;
    }
    operands.is_some_and(|[left, right]| {
        let (left, right) = (
            mask_comments_and_strings(left),
            mask_comments_and_strings(right),
        );
        expects_filled(&left, &right, owner) || expects_filled(&right, &left, owner)
    })
}

/// Whether `actual` is an owner result that `expected` spells as `Some(..)`
/// or `Ok(..)`, also element by element in an array or a tuple.
fn expects_filled(actual: &str, expected: &str, owner: Callee<'_>) -> bool {
    let plain = |side: &str| side.trim().trim_start_matches('&').trim_start().to_string();
    let (actual, expected) = (plain(actual), plain(expected));
    if is_filled(&expected) {
        return owner_results(&actual, owner)
            .any(|(start, end)| start == 0 && chain_end(&actual, end) == Some(actual.len()));
    }
    let (Some(actual), Some(expected)) = (elements(&actual), elements(&expected)) else {
        return false;
    };
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(&expected)
            .any(|(actual, expected)| expects_filled(actual, expected, owner))
}

/// Whether `masked` is one whole `Some(..)` or `Ok(..)`.
fn is_filled(masked: &str) -> bool {
    let bytes = masked.as_bytes();
    let Some(name_end) = ["Some", "Ok", "Option::Some", "Result::Ok"]
        .iter()
        .find_map(|name| {
            let rest = masked.strip_prefix(name)?;
            rest.starts_with(['(', ':']).then_some(name.len())
        })
    else {
        return false;
    };
    let mut open = name_end;
    if masked[open..].starts_with("::<") {
        match close_after(bytes, open + 2) {
            Some(close) => open = close + 1,
            None => return false,
        }
    }
    bytes.get(open) == Some(&b'(') && close_after(bytes, open) == Some(bytes.len() - 1)
}

/// The elements of an array or tuple expression.
fn elements(masked: &str) -> Option<Vec<&str>> {
    let bytes = masked.as_bytes();
    if !matches!(bytes.first(), Some(b'[' | b'(')) || close_after(bytes, 0)? + 1 != bytes.len() {
        return None;
    }
    let mut elements = Vec::new();
    let (mut from, mut at) = (1, 1);
    while at + 1 < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => at = close_after(bytes, at)?,
            b',' => {
                elements.push(&masked[from..at]);
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    let last = &masked[from..bytes.len() - 1];
    if !last.trim().is_empty() {
        elements.push(last);
    }
    Some(elements)
}

/// Where each owner call in `masked` starts, with its receiver or path, and
/// the end of its argument list.
fn owner_results<'a>(
    masked: &'a str,
    owner: Callee<'a>,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    masked.match_indices(owner.name).filter_map(move |(at, _)| {
        let [head, arguments] = input_ranges(masked, at, owner)?;
        Some((head.0, arguments.1 + 1))
    })
}

/// Methods that keep a `None` or `Err` what it is.
const KEEPS_EMPTY: [&str; 12] = [
    "and_then",
    "as_deref",
    "as_deref_mut",
    "as_mut",
    "as_ref",
    "cloned",
    "copied",
    "filter",
    "inspect",
    "map",
    "map_err",
    "ok",
];

/// The end of the methods called on an owner result that ends at `end`, as
/// far as they keep an empty result empty. `None` when one of them unwraps it.
fn chain_end(masked: &str, end: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut at = end;
    loop {
        let next = skip_space(bytes, at);
        if bytes.get(next) == Some(&b'?') {
            return None;
        }
        if bytes.get(next) != Some(&b'.') {
            return Some(at);
        }
        let name_start = skip_space(bytes, next + 1);
        let name_end = bytes[name_start..]
            .iter()
            .position(|byte| !is_word(*byte))
            .map_or(bytes.len(), |length| name_start + length);
        let name = &masked[name_start..name_end];
        if bytes.get(name_end) != Some(&b'(') {
            return Some(at);
        }
        if matches!(name, "unwrap" | "expect") {
            return None;
        }
        if !KEEPS_EMPTY.contains(&name) {
            return Some(at);
        }
        let Some(close) = close_after(bytes, name_end) else {
            return Some(at);
        };
        at = close + 1;
    }
}
