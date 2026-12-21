//! #20020: a whole-object equality that compares only values the owner
//! cannot have written.
//!
//! `c.add(20); let other = Bag { items: vec![20] };` followed by
//! `assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]))`
//! passes whatever `add` stores: neither operand is the receiver the test ran
//! the owner on. The whole-object effect observer credited it by kind alone.
//!
//! This module recognizes operands built only from literals, struct literals
//! of literals, `vec!`/`format!` around them, a few empty std constructors and
//! field reads of a local bound once (without `mut`) to such a value and
//! named nowhere else in the test. Anything else (a call, a method, a path,
//! a constant, `self`, a struct-update spread, an inline format capture, a
//! local the test also names elsewhere) may carry the owner's state, so the
//! plain verdict stands. It only withholds credit: a wrong reading can lower
//! credit but never raise it.

use super::{assertion_comparison_operands, mask_comments_and_strings};

/// Bound on how many `let` initializers one operand reading follows.
const MAX_BINDING_DEPTH: usize = 3;

/// Empty std constructors (`String::new()`) that hold no state of the owner.
const STD_EMPTY_CONSTRUCTORS: &[&str] = &[
    "String", "Vec", "BTreeMap", "BTreeSet", "HashMap", "HashSet", "VecDeque",
];

/// Whether both operands of the `assert_eq!`/`assert_ne!` `text` are values
/// no owner call in `body` can have written.
pub(super) fn compares_only_owner_independent_values(text: &str, body: &str) -> bool {
    let Some([left, right]) = assertion_comparison_operands(text) else {
        return false;
    };
    let body = Body(mask_comments_and_strings(body));
    let assertion = mask_comments_and_strings(text);
    [left, right]
        .into_iter()
        .all(|operand| body.independent(operand, &assertion, 0))
}

/// The masked test body.
struct Body(String);

impl Body {
    /// Whether `operand`, read inside `reading` (the assertion, or the
    /// initializer that names it), holds no value an owner call can write.
    fn independent(&self, operand: &str, reading: &str, depth: usize) -> bool {
        let masked = mask_comments_and_strings(operand);
        if masked.len() != operand.len()
            || masked.contains("..")
            || inline_capture(operand, &masked)
        {
            return false;
        }
        let mut at = 0usize;
        while let Some((start, word)) = next_word(&masked, at) {
            let end = start + word.len();
            at = end;
            let before = masked[..start].trim_end();
            let after = masked[end..].trim_start();
            if word.starts_with(|ch: char| ch.is_ascii_digit()) || matches!(word, "true" | "false")
            {
                continue;
            }
            if let Some(rest) = after.strip_prefix('!') {
                // Only value-building macros whose arguments are read here.
                if !matches!(word, "vec" | "format") || !rest.trim_start().starts_with(['(', '[']) {
                    return false;
                }
                continue;
            }
            if before.ends_with("::") {
                return false;
            }
            if before.ends_with('.') {
                // A field read is decided at its root; a method may run code.
                if after.starts_with('(') || after.starts_with("::") {
                    return false;
                }
                continue;
            }
            if after.starts_with(':') && !after.starts_with("::") {
                // A struct literal's field label.
                continue;
            }
            if word.starts_with(|ch: char| ch.is_uppercase()) {
                if after.starts_with('{') && !is_screaming_case(word) {
                    continue;
                }
                if let Some(rest) = after.strip_prefix("::")
                    && STD_EMPTY_CONSTRUCTORS.contains(&word)
                    && let Some(rest) = rest.trim_start().strip_prefix("new")
                    && let Some(rest) = rest.trim_start().strip_prefix('(')
                    && rest.trim_start().starts_with(')')
                {
                    at = masked.len() - rest.len();
                    continue;
                }
                if matches!(word, "Some" | "Ok" | "Err" | "None") && !after.starts_with("::") {
                    continue;
                }
                return false;
            }
            if after.starts_with('(') || !self.fresh_binding(word, reading, depth) {
                return false;
            }
        }
        true
    }

    /// Whether `name` is a local bound once by `let name = ..;` (no `mut`,
    /// no annotation) to an owner-independent value, and named nowhere in
    /// the test but that `let` and the reading that names it.
    fn fresh_binding(&self, name: &str, reading: &str, depth: usize) -> bool {
        if depth >= MAX_BINDING_DEPTH || matches!(name, "self" | "mut" | "ref" | "as" | "move") {
            return false;
        }
        if word_count(&self.0, name) != 1 + word_count(reading, name) {
            return false;
        }
        let Some(initializer) = single_let_initializer(&self.0, name) else {
            return false;
        };
        self.independent(initializer, initializer, depth + 1)
    }
}

/// The initializer of the one `let name = ..;` in the masked `body`.
fn single_let_initializer<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let mut found = None;
    let mut at = 0usize;
    while let Some((start, word)) = next_word(body, at) {
        at = start + word.len();
        if word != "let" {
            continue;
        }
        let rest = body[at..].trim_start();
        let Some(rest) = rest.strip_prefix(name) else {
            continue;
        };
        if rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
            continue;
        }
        let rest = rest.trim_start();
        let Some(value) = rest
            .strip_prefix('=')
            .filter(|value| !value.starts_with('='))
        else {
            return None;
        };
        if found.is_some() {
            return None;
        }
        let value_start = body.len() - value.len();
        found = Some(&body[value_start..value_start + statement_end(value)?]);
    }
    found
}

/// Offset of the `;` that ends the statement starting at `text`.
fn statement_end(text: &str) -> Option<usize> {
    let mut depth = 0isize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 => return Some(at),
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    None
}

/// A `{name}` / `{name:?}` capture inside a string of `operand`, which the
/// masked text hides.
fn inline_capture(operand: &str, masked: &str) -> bool {
    let (raw, shown) = (operand.as_bytes(), masked.as_bytes());
    raw.iter().enumerate().any(|(at, byte)| {
        *byte == b'{'
            && shown.get(at) != Some(&b'{')
            && raw
                .get(at + 1)
                .is_some_and(|next| next.is_ascii_alphabetic() || *next == b'_')
    })
}

/// The next identifier or number at or after byte `from`.
fn next_word(text: &str, from: usize) -> Option<(usize, &str)> {
    let rest = text.get(from..)?;
    let start = from + rest.find(|ch: char| ch.is_alphanumeric() || ch == '_')?;
    let len = text[start..]
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len() - start);
    Some((start, &text[start..start + len]))
}

/// Whole-word occurrences of `name` in `text`.
fn word_count(text: &str, name: &str) -> usize {
    let mut count = 0usize;
    let mut at = 0usize;
    while let Some((start, word)) = next_word(text, at) {
        at = start + word.len();
        count += usize::from(word == name);
    }
    count
}

fn is_screaming_case(name: &str) -> bool {
    name.chars().any(|ch| ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

#[cfg(test)]
mod tests;
