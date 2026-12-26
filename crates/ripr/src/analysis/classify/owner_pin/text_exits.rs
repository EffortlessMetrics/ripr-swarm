//! #21786: a text computed after early exits that all return a fixed text.
//!
//! `if n == 0 { return String::new(); }` before a `format!(..)` tail leaves a
//! test two sources for the result. A test that expects a fixed text none of
//! the early exits returns can only have read the tail.

use super::{collapse_whitespace, returns_leave_the_function, whole_word_offsets};

/// The text of every early `return` in an owner whose other exit is its tail.
/// `None` when one of them is computed, or leaves something else than the
/// owner.
pub(super) fn early_texts(body: &str, inner: &str, inner_text: &str) -> Option<Vec<String>> {
    // A `?` returns what its operand holds.
    if inner.contains('?') || !returns_leave_the_function(body) {
        return None;
    }
    let texts = whole_word_offsets(inner, "return").into_iter();
    let texts = texts.map(|offset| {
        let start = offset + "return".len();
        let end = start + inner[start..].find(';')?;
        fixed_text(&collapse_whitespace(&inner_text[start..end])).map(str::to_string)
    });
    texts.collect()
}

/// The text of `"a"`, `"a".to_string()`, `.to_owned()`, `.into()`,
/// `String::from("a")` or `String::new()`. A literal with an escape may spell
/// the text of another one, so it is not read.
pub(super) fn fixed_text(expression: &str) -> Option<&str> {
    let expression = expression.trim();
    if expression == "String::new()" {
        return Some("");
    }
    let literal = [".to_string()", ".to_owned()", ".into()"]
        .into_iter()
        .find_map(|method| expression.strip_suffix(method))
        .or_else(|| {
            let argument = expression.strip_prefix("String::from(")?;
            argument.strip_suffix(')')
        })
        .unwrap_or(expression);
    let text = literal.strip_prefix('"')?.strip_suffix('"')?;
    (!text.contains(['"', '\\'])).then_some(text)
}
