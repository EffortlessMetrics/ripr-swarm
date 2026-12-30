//! Changed lines that only gain or lose the comma that ends a list element
//! (#21212).
//!
//! Adding an argument, a field or a parameter also edits the line above it:
//!
//! ```text
//! -        b
//! +        b,
//! +        c,
//! ```
//!
//! The `b` line runs as before, and so does one that only gained a trailing
//! comma. No test can notice either, while the `c` line has a finding of its
//! own.
//!
//! The reading fails closed. The two texts must be equal except for one comma
//! at the end, and on the side without the comma the closing bracket must come
//! next: before another element the comma splits a value (`"a"` above `"b"` is
//! one Python string, `a` above `- b` one difference). The reader must find the
//! opening bracket too, and a comma that could turn a value into a tuple (`(a,)`, `x[a,]`)
//! keeps the finding. So does a macro call, which can read its own commas, a
//! TypeScript block, where a comma joins two statements, and any text the reader cannot follow: a string or block comment that
//! spans lines, or a `/` in TypeScript that could start a regular expression. A
//! line inside a string or comment that spans lines is text, not an element.

use super::{ChangedFile, reconstruct_old_source};
use crate::domain::LanguageId;
use std::collections::{BTreeMap, BTreeSet};

mod literal_lines;

/// Lines read back from a changed line to find the bracket it sits in.
pub(crate) const MAX_LINES_BACK: usize = 200;

/// Words that can stand before a parenthesis that is no call.
const KEYWORDS: [&str; 20] = [
    "and", "assert", "await", "case", "del", "elif", "else", "except", "for", "if", "in", "is",
    "lambda", "match", "not", "or", "return", "while", "with", "yield",
];

/// The changed lines of `changed` that only gain or lose an element's comma,
/// as `(added new-side line, removed old-side line)`. `new_source` is the
/// file after the change.
pub(crate) fn separator_only_lines(
    changed: &ChangedFile,
    new_source: &str,
    language: LanguageId,
) -> BTreeSet<(usize, usize)> {
    if language == LanguageId::Perl {
        return BTreeSet::new();
    }
    let comma_ends = |text: &str| text.trim_end().ends_with(',');
    if changed.removed_lines.is_empty()
        || !(changed
            .added_lines
            .iter()
            .any(|line| comma_ends(&line.text))
            || changed
                .removed_lines
                .iter()
                .any(|line| comma_ends(&line.text)))
    {
        return BTreeSet::new();
    }
    let added_text: BTreeMap<usize, &str> = changed
        .added_lines
        .iter()
        .map(|added| (added.line, added.text.as_str()))
        .collect();
    let pairs: Vec<(usize, usize)> = changed
        .aligned_counterparts()
        .into_iter()
        .filter_map(|(line, removed)| {
            differ_by_one_comma(&removed.text, added_text.get(&line)?)
                .then_some((line, removed.line))
        })
        .collect();
    if pairs.is_empty() {
        return BTreeSet::new();
    }
    let Some(old_source) = reconstruct_old_source(new_source, changed) else {
        return BTreeSet::new();
    };
    let old_lines: Vec<&str> = old_source.lines().collect();
    let new_lines: Vec<&str> = new_source.lines().collect();
    let old_code = literal_lines::lines_in_code(&old_source, language);
    let new_code = literal_lines::lines_in_code(new_source, language);
    let in_code = |lines: &[bool], line: usize| {
        line.checked_sub(1)
            .and_then(|index| lines.get(index))
            .is_some_and(|code| *code)
    };
    pairs
        .into_iter()
        .filter(|(line, old_line)| {
            if !in_code(&old_code, *old_line) || !in_code(&new_code, *line) {
                return false;
            }
            // The side without the comma says whether the element is the last.
            let (lines, line) = if comma_ends(added_text[line]) {
                (&old_lines, *old_line)
            } else {
                (&new_lines, *line)
            };
            ends_the_list(lines, line, language)
        })
        .collect()
}

/// Whether the texts are equal except for one comma at the end of one.
pub(crate) fn differ_by_one_comma(old: &str, new: &str) -> bool {
    let (old, new) = (old.trim_end(), new.trim_end());
    let element = match (old.strip_suffix(','), new.strip_suffix(',')) {
        (Some(element), None) if element == new => element,
        (None, Some(element)) if element == old => element,
        _ => return false,
    };
    !element.trim().is_empty() && !element.ends_with([',', '(', '[', '{', '<'])
}

/// Whether `line` (1-based), which has no comma, is the last element of a
/// list that a trailing comma does not change.
fn ends_the_list(lines: &[&str], line: usize, language: LanguageId) -> bool {
    let next = lines
        .iter()
        .skip(line)
        .map(|text| code(text, language))
        .find(|text| text.as_ref().is_none_or(|text| !text.trim().is_empty()))
        .flatten()
        .and_then(|text| text.trim_start().chars().next());
    let Some(closing @ (')' | ']' | '}')) = next else {
        return false;
    };
    let Some(opening) = enclosing_bracket(lines, line, language) else {
        return false;
    };
    let before = &opening.before;
    if before.ends_with('!')
        || is_typescript(language) && opening.bracket == '{' && !opens_an_object(before)
    {
        return false;
    }
    match (closing, language) {
        (')', LanguageId::Python) => is_call(before) && !after_raise_or_from(before),
        (')', LanguageId::Rust) => is_call(before),
        // `{1: 5}[` indexes a value too.
        (']', LanguageId::Python) => !is_value(before) && !before.ends_with('}'),
        _ => true,
    }
}

/// The nearest unclosed bracket before the end of a line.
struct Opening {
    bracket: char,
    /// The code before it on its line.
    before: String,
}

fn enclosing_bracket(lines: &[&str], line: usize, language: LanguageId) -> Option<Opening> {
    let mut closed = Vec::new();
    for text in lines.get(..line)?.iter().rev().take(MAX_LINES_BACK) {
        let code = code(text, language)?;
        for (index, ch) in code.char_indices().rev() {
            match ch {
                ')' | ']' | '}' => closed.push(ch),
                '(' | '[' | '{' => {
                    let closing = match ch {
                        '(' => ')',
                        '[' => ']',
                        _ => '}',
                    };
                    match closed.pop() {
                        None => {
                            return Some(Opening {
                                bracket: ch,
                                before: code[..index].to_string(),
                            });
                        }
                        Some(found) if found != closing => return None,
                        Some(_) => {}
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// The code of one line without its comment, with every string literal read
/// as `s`. `None` when the line cannot be read on its own.
fn code(line: &str, language: LanguageId) -> Option<String> {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(ch) = rest.chars().next() {
        if language == LanguageId::Python && ch == '#' {
            break;
        }
        if language != LanguageId::Python && ch == '/' {
            if rest.starts_with("//") {
                break;
            }
            if rest.starts_with("/*") || is_typescript(language) {
                return None;
            }
        }
        if rest.starts_with("*/") || rest.starts_with("\"\"\"") || rest.starts_with("'''") {
            return None;
        }
        let literal = match ch {
            '`' => return None,
            // A raw string ends at its own marker, not at the next quote.
            '"' if language == LanguageId::Rust && out.ends_with(['r', '#']) => return None,
            '"' => Some(string_length(rest, '"')?),
            '\'' if language == LanguageId::Rust => char_literal_length(rest),
            '\'' => Some(string_length(rest, '\'')?),
            _ => None,
        };
        match literal {
            Some(length) => {
                out.push('s');
                rest = &rest[length..];
            }
            None => {
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
    }
    Some(out)
}

fn is_typescript(language: LanguageId) -> bool {
    matches!(language, LanguageId::TypeScript | LanguageId::JavaScript)
}

/// Bytes of the string literal at the start of `text`, both quotes included.
fn string_length(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().skip(1).find_map(|(index, ch)| {
        let ends = ch == quote && !escaped;
        escaped = ch == '\\' && !escaped;
        ends.then_some(index + ch.len_utf8())
    })
}

/// Bytes of a Rust character literal; `None` for a lifetime.
fn char_literal_length(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().skip(1);
    let (_, first) = chars.next()?;
    if first == '\\' {
        return string_length(text, '\'');
    }
    let (index, second) = chars.next()?;
    (second == '\'').then_some(index + 1)
}

/// Whether a brace after `before` opens an object or a name list. In a block a
/// comma joins two statements: `return a` and `return a,` differ when a value
/// follows on the next line.
fn opens_an_object(before: &str) -> bool {
    let before = before.trim_end();
    let first_word = before.split_whitespace().next().unwrap_or_default();
    if first_word == "case" || first_word.starts_with("default:") {
        return false;
    }
    let name_list = ["import", "export", "const", "return"]
        .iter()
        .any(|word| before.split_whitespace().next_back() == Some(*word));
    name_list || before.ends_with(['(', '[', ',', ':', '?', '&', '|', '='])
}

/// Whether `before` ends in a name or value, so a bracket after it applies to
/// it.
fn is_value(before: &str) -> bool {
    let word_length = before
        .chars()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .map(char::len_utf8)
        .sum::<usize>();
    let word = &before[before.len() - word_length..];
    if word.is_empty() {
        return before.ends_with([')', ']']);
    }
    !KEYWORDS.contains(&word)
}

/// Whether a parenthesis after `before` opens arguments or parameters.
fn is_call(before: &str) -> bool {
    is_value(before) || before.ends_with('>') && !before.ends_with("=>") && !before.ends_with("->")
}

/// Whether a Python `raise` or `from` stands before the parenthesis. Rust
/// names functions `from`, so the shared keyword list leaves them out.
fn after_raise_or_from(before: &str) -> bool {
    before
        .rsplit(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .next()
        .is_some_and(|word| matches!(word, "raise" | "from"))
}

#[cfg(test)]
mod tests;
