//! Whether an assertion's text refers to the owner by name in code (#19178).
//!
//! The owner-name credit branches used to match the name as a whole word
//! anywhere in the assertion text, so a string that merely spelled the name
//! (`b["render"] == "string"`, `name == "render"`) read as an observation of
//! `Box.render`. A string literal is data, not a reference: its contents are
//! blanked before the name is looked for. An f-string keeps its contents,
//! because its replacement fields are code (`f"{render('a')}"`).
//!
//! The name of a keyword argument (`dict(render="string")`) names a parameter
//! of the function being called, so it is not a reference either.
//!
//! A method name is collision-prone on its own (a keyword argument
//! `dict(render=...)`, a local called `render`), so it counts only as an
//! attribute (`.render`) or a call (`render(`), the two spellings a bound
//! method reference can take.

use super::has_identifier_boundary;

/// `text` with the contents of plain (non-f) quoted strings blanked,
/// byte-for-byte, so offsets still index `text`.
fn blank_plain_strings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<(char, bool)> = None;
    let mut escaped = false;
    // The identifier-like run just before the current position: a string
    // prefix such as `f`, `rb` or `Rf` when a quote follows it.
    let mut prefix = String::new();
    for ch in text.chars() {
        match quote {
            Some((active, keep)) => {
                let closes = !escaped && ch == active;
                escaped = !escaped && ch == '\\';
                if closes {
                    quote = None;
                    out.push(ch);
                } else if keep {
                    out.push(ch);
                } else {
                    out.extend(std::iter::repeat_n('_', ch.len_utf8()));
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    let formatted = prefix.len() <= 2
                        && prefix.chars().any(|c| c.eq_ignore_ascii_case(&'f'))
                        && prefix.chars().all(|c| matches!(c, 'f' | 'F' | 'r' | 'R'));
                    quote = Some((ch, formatted));
                    escaped = false;
                    prefix.clear();
                } else if crate::analysis::is_name_letter(ch) || ch == '_' {
                    prefix.push(ch);
                } else {
                    prefix.clear();
                }
                out.push(ch);
            }
        }
    }
    out
}

/// Byte offsets where `token` stands as a whole identifier outside plain
/// string literals.
fn code_occurrences<'a>(blanked: &'a str, token: &'a str) -> impl Iterator<Item = usize> + 'a {
    blanked
        .match_indices(token)
        .map(|(idx, _)| idx)
        .filter(move |idx| has_identifier_boundary(blanked, *idx, token.len()))
}

/// Whether `text` names `token` in code, not only inside a string literal.
pub(super) fn names_in_code(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let blanked = blank_plain_strings(text);
    code_occurrences(&blanked, token)
        .any(|idx| !is_keyword_argument_name(&blanked, idx, token.len()))
}

/// Whether the identifier at `idx` is the name of a keyword argument
/// (`dict(render="string")`): it follows `(` or `,` and a single `=` follows
/// it. That names a parameter of the called function, not the owner.
fn is_keyword_argument_name(blanked: &str, idx: usize, len: usize) -> bool {
    let after = blanked[idx + len..].trim_start();
    let before = blanked[..idx].trim_end();
    after.starts_with('=')
        && !after.starts_with("==")
        && (before.ends_with('(') || before.ends_with(','))
}

/// Whether `text` refers to a method called `token` in code: as an attribute
/// (`.token`) or as a call (`token(`).
pub(super) fn references_method_in_code(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let blanked = blank_plain_strings(text);
    code_occurrences(&blanked, token).any(|idx| {
        blanked[..idx].trim_end().ends_with('.')
            || blanked[idx + token.len()..].trim_start().starts_with('(')
    })
}

#[cfg(test)]
mod tests;
