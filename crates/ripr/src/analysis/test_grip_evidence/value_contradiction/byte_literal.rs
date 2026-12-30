//! #19705: read a byte literal (`b'3'`) as the `u8` integer it is, so the
//! both-versions fold evaluates `digit(b'3')` like `digit(51)` and
//! `b - b'0'` like `b - 48`.
//!
//! The fold reads integer text only. A byte literal in an asserted call left
//! the call unevaluated, so a change no asserted input separates kept its
//! `exposed` reading; a byte literal in the owner left both versions
//! unevaluated, so a separating input was never confirmed. The rewrite here
//! is exact or absent: `b'3'` becomes `51u8`, the literal's own type and
//! value, and the fold then runs unchanged. Anything that is not one plain
//! byte literal keeps its text:
//!
//! - printable ASCII other than `'` and `\`, and the escapes `\n`, `\r`,
//!   `\t`, `\\`, `\0`, `\'`, `\"` and `\xNN`, are read; any other spelling is
//!   left alone;
//! - `char` literals, lifetimes, strings, byte strings, raw strings and
//!   comments are skipped, so a `b'3'` written inside one is not code and is
//!   not rewritten.

use crate::analysis::facts::{FunctionSummary, TestSummary};

/// `text` with every byte literal in code position rewritten to its `u8`
/// integer literal, or `None` when it holds none.
pub(super) fn read_byte_literals(text: &str) -> Option<String> {
    if !text.contains("b'") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut at = 0usize;
    let mut rewritten = false;
    while at < bytes.len() {
        let next = match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => line_comment_end(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => block_comment_end(bytes, at),
            b'"' => string_end(bytes, at),
            b'r' if !follows_word(bytes, at) || follows_byte_prefix(bytes, at) => {
                raw_string_end(bytes, at).unwrap_or(at + 1)
            }
            b'\'' => char_literal_end(bytes, at).unwrap_or(at + 1),
            b'b' if bytes.get(at + 1) == Some(&b'\'') && !follows_word(bytes, at) => {
                match byte_literal(bytes, at) {
                    Some((value, end)) => {
                        out.push_str(&text[copied..at]);
                        out.push_str(&format!("{value}u8"));
                        copied = end;
                        rewritten = true;
                        end
                    }
                    // Not a byte literal this reader knows: step over the
                    // quoted run so its content is not read as code.
                    None => char_literal_end(bytes, at + 1).unwrap_or(at + 2),
                }
            }
            _ => at + 1,
        };
        at = next;
    }
    if !rewritten {
        return None;
    }
    out.push_str(&text[copied..]);
    Some(out)
}

/// The change with every byte literal read as its integer, or `None` when its
/// texts hold none.
pub(super) fn read_in_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> Option<RewrittenChange> {
    let in_owner = owner.body.contains("b'") || before.contains("b'") || after.contains("b'");
    if !in_owner && !tests.iter().any(|test| test.body.contains("b'")) {
        return None;
    }
    rewrite_change(owner, before, after, tests, read_byte_literals)
}

/// An owner, its `before` and `after` texts, and its tests.
pub(super) type RewrittenChange = (FunctionSummary, String, String, Vec<TestSummary>);

/// The change with `read` applied to each of its texts, or `None` when `read`
/// changes none of them. Each test's body and assertion texts are rewritten
/// alike, so an assertion is still found in its body.
pub(super) fn rewrite_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    read: impl Fn(&str) -> Option<String>,
) -> Option<RewrittenChange> {
    let body = read(owner.body.as_str());
    let read_before = read(before);
    let read_after = read(after);
    let mut any = body.is_some() || read_before.is_some() || read_after.is_some();
    let tests: Vec<TestSummary> = tests
        .iter()
        .map(|test| {
            let mut test = (*test).clone();
            if let Some(body) = read(test.body.as_str()) {
                test.body = body.into();
                any = true;
            }
            for assertion in &mut test.assertions {
                if let Some(text) = read(&assertion.text) {
                    assertion.text = text;
                    any = true;
                }
            }
            test
        })
        .collect();
    any.then(|| {
        (
            FunctionSummary {
                body: body.map_or_else(|| owner.body.clone(), Into::into),
                ..owner.clone()
            },
            read_before.unwrap_or_else(|| before.to_string()),
            read_after.unwrap_or_else(|| after.to_string()),
            tests,
        )
    })
}

pub(super) fn is_word(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

pub(super) fn follows_word(bytes: &[u8], at: usize) -> bool {
    at > 0 && is_word(bytes[at - 1])
}

/// Whether the byte before `at` is a lone `b` prefix (`br"…"`).
pub(super) fn follows_byte_prefix(bytes: &[u8], at: usize) -> bool {
    at > 0 && bytes[at - 1] == b'b' && !follows_word(bytes, at - 1)
}

pub(super) fn line_comment_end(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |offset| at + offset)
}

pub(super) fn block_comment_end(bytes: &[u8], at: usize) -> usize {
    let mut depth = 0usize;
    let mut index = at;
    while index < bytes.len() {
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            depth += 1;
            index += 2;
        } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
            depth = depth.saturating_sub(1);
            index += 2;
            if depth == 0 {
                return index;
            }
        } else {
            index += 1;
        }
    }
    bytes.len()
}

/// The index after the string opened by the `"` at `at`.
pub(super) fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut index = at + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

/// The index after the raw string whose `r` is at `at`, if one starts there.
pub(super) fn raw_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut index = at + 1;
    let mut hashes = 0usize;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        index += 1;
    }
    if bytes.get(index) != Some(&b'"') {
        return None;
    }
    index += 1;
    while index < bytes.len() {
        if bytes[index] == b'"'
            && bytes[index + 1..]
                .iter()
                .take(hashes)
                .filter(|byte| **byte == b'#')
                .count()
                == hashes
        {
            return Some(index + 1 + hashes);
        }
        index += 1;
    }
    Some(bytes.len())
}

/// The index after the quoted literal whose opening `'` is at `at`; `None`
/// for a lifetime or loop label.
pub(super) fn char_literal_end(bytes: &[u8], at: usize) -> Option<usize> {
    match *bytes.get(at + 1)? {
        b'\\' => {
            // The escaped byte is skipped whole, so `'\''` closes at its
            // second quote.
            // A snippet cut off after the backslash has nothing to search.
            let rest = bytes.get(at + 3..)?;
            let close = rest.iter().position(|byte| *byte == b'\'')?;
            // A `char` escape is at most `\u{10FFFF}`.
            (close <= 9).then_some(at + 3 + close + 1)
        }
        b'\'' => None,
        first => {
            // One scalar value: its UTF-8 length follows from the lead byte.
            let width = match first {
                0x00..=0x7f => 1,
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                _ => 4,
            };
            (bytes.get(at + 1 + width) == Some(&b'\'')).then_some(at + 2 + width)
        }
    }
}

/// The value of the byte literal whose `b` is at `at` and the index after
/// its closing quote.
fn byte_literal(bytes: &[u8], at: usize) -> Option<(u8, usize)> {
    let first = *bytes.get(at + 2)?;
    let (value, close) = if first == b'\\' {
        match *bytes.get(at + 3)? {
            b'n' => (b'\n', at + 4),
            b'r' => (b'\r', at + 4),
            b't' => (b'\t', at + 4),
            b'\\' => (b'\\', at + 4),
            b'0' => (0, at + 4),
            b'\'' => (b'\'', at + 4),
            b'"' => (b'"', at + 4),
            b'x' => {
                let digits = bytes.get(at + 4..at + 6)?;
                let digits = std::str::from_utf8(digits).ok()?;
                if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                    return None;
                }
                (u8::from_str_radix(digits, 16).ok()?, at + 6)
            }
            _ => return None,
        }
    } else if (0x20..=0x7e).contains(&first) && first != b'\'' {
        (first, at + 3)
    } else {
        return None;
    };
    if bytes.get(close) != Some(&b'\'') || bytes.get(close + 1).copied().is_some_and(is_word) {
        return None;
    }
    Some((value, close + 1))
}

#[cfg(test)]
mod tests;
