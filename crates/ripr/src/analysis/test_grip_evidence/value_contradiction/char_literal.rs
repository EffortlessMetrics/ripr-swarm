//! #21280: read a `char` parameter as its code point, so the both-versions
//! fold evaluates `f('a', 9)` against `c == 'a' && n > 5` like `f(97, 9)`
//! against `c == 97 && n > 5`.
//!
//! The fold reads integers and booleans. A `char` parameter left every call
//! unevaluated, so a change that no asserted input separates kept its
//! `exposed` reading. Two `char` values compare, order and match exactly as
//! their code points do, and `c as u32` is that code point. The rewrite reads
//! the word `char` as `u32` and each plain `char` literal as its code point. A
//! `char` method has no `u32` form that the fold reads, so such an owner stays
//! unevaluated.
//!
//! An owner that returns a `char` is left alone: its assertions compare text
//! that the rewrite would have to change too (`f(1).to_string()`).

use super::byte_literal::{
    RewrittenChange, block_comment_end, char_literal_end, follows_byte_prefix, follows_word,
    is_word, line_comment_end, raw_string_end, rewrite_change, string_end,
};
use crate::analysis::facts::{FunctionSummary, TestSummary};

/// The change with `char` read as its code point, or `None` when the owner
/// takes no `char` or returns one.
pub(super) fn read_in_change(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> Option<RewrittenChange> {
    if !takes_char(owner.body.as_str()) {
        return None;
    }
    rewrite_change(owner, before, after, tests, read_chars)
}

/// Whether the function takes a `char` and returns none, so that its `char`
/// values can be read as code points on every surface. A parameter that is
/// itself called `char` would become a second `u32`, so it is left alone.
pub(super) fn takes_char(function: &str) -> bool {
    function
        .split('{')
        .next()
        .and_then(|signature| signature.rsplit_once("->"))
        .is_some_and(|(parameters, returned)| {
            names_char(parameters) && !names_char(returned) && !binds_char(parameters)
        })
}

/// `char: char`, but not `char::from(..)`.
fn binds_char(parameters: &str) -> bool {
    parameters.match_indices("char").any(|(at, name)| {
        let after = parameters[at + name.len()..].trim_start();
        !follows_word(parameters.as_bytes(), at)
            && after.starts_with(':')
            && !after.starts_with("::")
    })
}

fn names_char(text: &str) -> bool {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|word| word == "char")
}

/// `text` with every `char` literal in code position rewritten to its code
/// point and the type `char` to `u32`, or `None` when it holds neither.
pub(super) fn read_chars(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut at = 0usize;
    let mut rewritten = false;
    while at < bytes.len() {
        let mut replaced = None;
        let next = match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => line_comment_end(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => block_comment_end(bytes, at),
            b'"' => string_end(bytes, at),
            b'r' if !follows_word(bytes, at) || follows_byte_prefix(bytes, at) => {
                raw_string_end(bytes, at).unwrap_or(at + 1)
            }
            // A byte literal is not a `char`.
            b'b' if bytes.get(at + 1) == Some(&b'\'') && !follows_word(bytes, at) => {
                char_literal_end(bytes, at + 1).unwrap_or(at + 2)
            }
            b'\'' => match char_literal_end(bytes, at) {
                Some(end) => {
                    replaced = code_point(&text[at + 1..end - 1]).map(|code| format!("{code}u32"));
                    end
                }
                None => at + 1,
            },
            b'c' if text[at..].starts_with("char")
                && !follows_word(bytes, at)
                && !bytes.get(at + 4).copied().is_some_and(is_word) =>
            {
                replaced = Some("u32".to_string());
                at + 4
            }
            _ => at + 1,
        };
        if let Some(replacement) = replaced {
            out.push_str(&text[copied..at]);
            out.push_str(&replacement);
            copied = next;
            rewritten = true;
        }
        at = next;
    }
    rewritten.then(|| out + &text[copied..])
}

/// The code point of the text between the quotes of a `char` literal: one
/// character, or an escape. `None` for any other spelling.
fn code_point(spelled: &str) -> Option<u32> {
    let Some(escape) = spelled.strip_prefix('\\') else {
        let mut characters = spelled.chars();
        let code = characters.next()?;
        return characters.next().is_none().then(|| u32::from(code));
    };
    let code = match escape {
        "n" => '\n',
        "r" => '\r',
        "t" => '\t',
        "0" => '\0',
        "\\" => '\\',
        "'" => '\'',
        "\"" => '"',
        _ => {
            let digits = escape
                .strip_prefix("u{")
                .and_then(|escape| escape.strip_suffix('}'))
                .or_else(|| escape.strip_prefix('x'))?;
            char::from_u32(u32::from_str_radix(&digits.replace('_', ""), 16).ok()?)?
        }
    };
    Some(u32::from(code))
}

#[cfg(test)]
mod tests;
