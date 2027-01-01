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
use crate::analysis::body_memo::BodyMemo;
use std::collections::HashMap;
use std::rc::Rc;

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
    let body = Body {
        raw: body,
        masked: mask_comments_and_strings(body),
        externals: Vec::new(),
    };
    let assertion = mask_comments_and_strings(text);
    [left, right]
        .into_iter()
        .all(|operand| body.independent(operand, &assertion, 0))
}

/// #20024: the same reading for an assertion inside the one same-file
/// helper the test calls. A helper parameter reads as owner-independent
/// only when every call passes an owner-independent argument at its
/// position (read in the test body, so `&other` follows `other`'s one
/// fresh `let`); the operands are then read in the helper body, whose own
/// fresh locals count the same way. Only withholding: a wrong reading can
/// lower credit but never raise it.
pub(super) fn compares_only_owner_independent_values_via_helper(
    text: &str,
    test_body: &str,
    callee_bodies: &dyn Fn(&str) -> Vec<String>,
) -> bool {
    let Some([left, right]) = assertion_comparison_operands(text) else {
        return false;
    };
    let Some((helper_body, parameters)) =
        super::helper_literal_argument::same_file_helper_parameters(text, test_body, callee_bodies)
    else {
        return false;
    };
    let test = Body {
        raw: test_body,
        masked: mask_comments_and_strings(test_body),
        externals: Vec::new(),
    };
    let externals = parameters
        .into_iter()
        .map(|(name, arguments)| {
            let independent = !arguments.is_empty()
                && arguments
                    .iter()
                    .all(|argument| test.independent(argument.trim(), argument.trim(), 0));
            (name, independent)
        })
        .collect();
    let body = Body {
        raw: &helper_body,
        masked: mask_comments_and_strings(&helper_body),
        externals,
    };
    let assertion = mask_comments_and_strings(text);
    [left, right]
        .into_iter()
        .all(|operand| body.independent(operand, &assertion, 0))
}

/// The test body and its masked text, which keeps the raw byte offsets.
struct Body<'a> {
    raw: &'a str,
    masked: String,
    /// Names read as already judged owner-independent (`true`) or not
    /// (`false`): helper parameters resolved at their call sites (#20024).
    externals: Vec<(String, bool)>,
}

impl Body<'_> {
    /// Whether the raw `operand`, read inside the masked `reading` (the
    /// assertion, or the initializer that names it), holds no value an owner
    /// call can write.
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
        if let Some((_, independent)) = self.externals.iter().find(|(external, _)| external == name)
        {
            return *independent;
        }
        if body_word_count(&self.masked, name) != 1 + word_count(reading, name) {
            return false;
        }
        // The raw initializer keeps its strings, so an inline capture
        // (`let shown = format!("{c:?}");`) is still seen.
        let Some(range) = single_let_initializer(&self.masked, name) else {
            return false;
        };
        let (Some(raw), Some(masked)) = (self.raw.get(range.clone()), self.masked.get(range))
        else {
            return false;
        };
        self.independent(raw, masked, depth + 1)
    }
}

/// The byte range of the initializer of the one `let name = ..;` in the
/// masked `body`.
fn single_let_initializer(body: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let mut found = None;
    for (start, word) in body.match_indices("let") {
        let word_char = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
        let after = &body[start + word.len()..];
        if body[..start].ends_with(word_char) || after.starts_with(word_char) {
            continue;
        }
        let rest = after.trim_start();
        let Some(rest) = rest.strip_prefix(name) else {
            continue;
        };
        if rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_') {
            continue;
        }
        let rest = rest.trim_start();
        let value = rest
            .strip_prefix('=')
            .filter(|value| !value.starts_with('='))?;
        if found.is_some() {
            return None;
        }
        let value_start = body.len() - value.len();
        found = Some(value_start..value_start + statement_end(value)?);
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
/// masked text hides. Masking keeps byte offsets and `{` is one byte, so the
/// two texts align at each `{`; the capture's name may be any identifier
/// start, ASCII or not (`{σ:?}`).
fn inline_capture(operand: &str, masked: &str) -> bool {
    let shown = masked.as_bytes();
    operand.char_indices().any(|(at, ch)| {
        ch == '{'
            && shown.get(at) != Some(&b'{')
            && operand[at + 1..]
                .chars()
                .next()
                .is_some_and(|next| next.is_alphabetic() || next == '_')
    })
}

/// The next identifier or number at or after byte `from`.
fn next_word(text: &str, from: usize) -> Option<(usize, &str)> {
    let rest = text.get(from..)?;
    let start = from + rest.find(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')?;
    let len = text[start..]
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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

/// [`word_count`] in a masked test body, whose words are counted once: every
/// assertion of the test asks about the names it reads.
fn body_word_count(masked: &str, name: &str) -> usize {
    thread_local! {
        static COUNTS: BodyMemo<Rc<HashMap<String, usize>>> = const { BodyMemo::new() };
    }
    let counts = COUNTS.with(|memo| {
        memo.get_or_read(masked, "", || {
            let mut counts = HashMap::new();
            let mut at = 0usize;
            while let Some((start, word)) = next_word(masked, at) {
                at = start + word.len();
                *counts.entry(word.to_string()).or_default() += 1;
            }
            Rc::new(counts)
        })
    });
    counts.get(name).copied().unwrap_or(0)
}

fn is_screaming_case(name: &str) -> bool {
    name.chars().any(|ch| ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

#[cfg(test)]
mod tests;
