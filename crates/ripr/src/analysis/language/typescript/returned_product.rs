//! Tests that build a returned function and never run it (#21371).
//!
//! `export const run = (x) => () => inner(x)` runs `inner` only when the
//! function `run(x)` returns is called. A test that checks no more than what
//! that function is (`expect(typeof run(2)).toBe('function')`) does not reach
//! `inner`. Any other use (a call, an argument, a stored value) may run it.

use super::classifier::ts_mask_literals_and_comments;
use super::mock_payload_guard::identifier_offsets;
use super::*;

/// Whether every call of the exported `entry` in the test's body leaves the
/// function it returns alone. `false` when the body shows no such call: a
/// helper may hold it.
pub(super) fn test_only_builds(test: &TypeScriptTest, entry: &str) -> bool {
    let masked = ts_mask_literals_and_comments(&test.body_text);
    let mut locals: Vec<&str> = test
        .imports_in_file
        .iter()
        .filter(|import| import.imported.as_deref() == Some(entry))
        .map(|import| import.local.as_str())
        .collect();
    locals.push(entry);
    let mut calls = locals.iter().flat_map(|local| {
        identifier_offsets(&masked, local)
            .into_iter()
            .map(|at| (at, at + local.len()))
    });
    let Some(first) = calls.next() else {
        return false;
    };
    std::iter::once(first)
        .chain(calls)
        .all(|(start, end)| only_inspects_product(&masked, start, end))
}

/// Whether the mention at `start..end` is a call whose result is only looked
/// at, there or through the `const` it is bound to.
fn only_inspects_product(code: &str, start: usize, end: usize) -> bool {
    let Some(close) = code[end..]
        .starts_with('(')
        .then(|| matching_paren(code, end))
        .flatten()
    else {
        return false;
    };
    if is_only_inspected(code, start, close + 1) {
        return true;
    }
    let before = code[..start].trim_end();
    let Some(name) = before
        .strip_suffix('=')
        .map(str::trim_end)
        .and_then(|head| head.rsplit_once(char::is_whitespace))
        .filter(|(head, _)| head.trim_end().ends_with("const"))
        .map(|(_, name)| name)
    else {
        return false;
    };
    code[close + 1..].starts_with([';', '\n'])
        && !name.is_empty()
        && name.chars().all(is_javascript_identifier_char)
        && identifier_offsets(code, name)
            .into_iter()
            .filter(|at| !(before[..before.len() - 1].trim_end().len() == at + name.len()))
            .all(|at| is_only_inspected(code, at, at + name.len()))
}

/// Whether the expression at `start..end` is the operand of `typeof` or the
/// whole subject of an `expect(..)` that asks what it is. `toThrow` and any
/// matcher not listed may call it.
fn is_only_inspected(code: &str, start: usize, end: usize) -> bool {
    const LOOKS: [&str; 5] = [
        ".toBeDefined(",
        ".toBeInstanceOf(",
        ".toBeTruthy(",
        ".toBeTypeOf(",
        ".toEqual(expect.any(",
    ];
    let before = code[..start].trim_end();
    let after = code[end..].trim_start();
    let is_word = |text: &str, word: &str| {
        text.strip_suffix(word).is_some_and(|head| {
            head.chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
    };
    if is_word(before, "typeof") {
        return !after.starts_with(['(', '.', '[', '?']);
    }
    before
        .strip_suffix('(')
        .is_some_and(|head| is_word(head.trim_end(), "expect"))
        && after
            .strip_prefix(')')
            .is_some_and(|rest| LOOKS.iter().any(|look| rest.trim_start().starts_with(look)))
}

/// Byte offset of the `)` closing the `(` at `open`.
fn matching_paren(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in code[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}
