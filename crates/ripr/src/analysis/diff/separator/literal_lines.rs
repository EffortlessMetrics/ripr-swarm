//! Lines that end inside a string or comment which spans lines.
//!
//! A line in the middle of a multi-line string can look like a list element.
//! The comma it gains is then part of the text, and the value changes:
//!
//! ```python
//! QUERY = """
//! SELECT (
//!   name,
//! )
//! """
//! ```
//!
//! The file is read once from its top. Where the reader loses its way, as at a
//! quote that is not closed on its line, every later line counts as inside.

use super::{char_literal_length, is_typescript, string_length};
use crate::domain::LanguageId;

/// What a multi-line literal needs to end.
enum Open {
    /// A string that ends at this text; a backslash escapes when `escapes`.
    Text { end: String, escapes: bool },
    /// Nested Rust block comments, or one of another language.
    Comment { depth: usize },
    /// A template literal of TypeScript.
    Template,
}

/// For each line, whether both its start and its end are in code.
pub(super) fn lines_in_code(source: &str, language: LanguageId) -> Vec<bool> {
    let total = source.lines().count();
    let mut found = Vec::with_capacity(total);
    let mut reader = Reader {
        language,
        open: None,
        substitutions: Vec::new(),
    };
    for line in source.lines() {
        let starts_in_code = reader.open.is_none();
        if !reader.read_line(line) {
            break;
        }
        found.push(starts_in_code && reader.open.is_none());
    }
    found.resize(total, false);
    found
}

struct Reader {
    language: LanguageId,
    open: Option<Open>,
    /// Open braces of each `${` a template is waiting for.
    substitutions: Vec<usize>,
}

impl Reader {
    /// Read one line; `false` when it cannot be followed.
    fn read_line(&mut self, line: &str) -> bool {
        let mut rest = line;
        let mut before = String::new();
        while let Some(ch) = rest.chars().next() {
            let length = match &mut self.open {
                Some(Open::Text { end, escapes }) => {
                    if rest.starts_with(end.as_str()) {
                        let length = end.len();
                        self.open = None;
                        before.push('s');
                        length
                    } else if *escapes && ch == '\\' {
                        escaped_length(rest)
                    } else {
                        ch.len_utf8()
                    }
                }
                Some(Open::Comment { depth }) => {
                    if rest.starts_with("*/") {
                        *depth -= 1;
                        if *depth == 0 {
                            self.open = None;
                        }
                        2
                    } else if self.language == LanguageId::Rust && rest.starts_with("/*") {
                        *depth += 1;
                        2
                    } else {
                        ch.len_utf8()
                    }
                }
                Some(Open::Template) => {
                    if ch == '`' {
                        self.open = None;
                        before.push('s');
                        1
                    } else if rest.starts_with("${") {
                        self.open = None;
                        self.substitutions.push(0);
                        2
                    } else if ch == '\\' {
                        escaped_length(rest)
                    } else {
                        ch.len_utf8()
                    }
                }
                None => match self.code_length(rest, ch, &mut before) {
                    Some(0) => return true,
                    Some(length) => length,
                    None => return false,
                },
            };
            rest = &rest[length..];
        }
        true
    }

    /// Bytes read at `ch` in code: 0 at a line comment, `None` when lost.
    fn code_length(&mut self, rest: &str, ch: char, before: &mut String) -> Option<usize> {
        let python = self.language == LanguageId::Python;
        let rust = self.language == LanguageId::Rust;
        if python && ch == '#' || !python && rest.starts_with("//") {
            return Some(0);
        }
        if !python && rest.starts_with("/*") {
            self.open = Some(Open::Comment { depth: 1 });
            return Some(2);
        }
        let length = match ch {
            '"' | '\'' if python => {
                let end = ch.to_string().repeat(3);
                if rest.starts_with(&end) {
                    self.open = Some(Open::Text { end, escapes: true });
                    return Some(3);
                }
                // A backslash carries the string to the next line.
                string_length(rest, ch)?
            }
            '"' if rust => {
                let hashes = before.len() - before.trim_end_matches('#').len();
                let prefix = before.trim_end_matches('#');
                let word = &prefix[prefix.trim_end_matches(is_word).len()..];
                let raw = matches!(word, "r" | "br" | "cr");
                self.open = Some(Open::Text {
                    end: if raw {
                        format!("\"{}", "#".repeat(hashes))
                    } else {
                        "\"".to_string()
                    },
                    escapes: !raw,
                });
                return Some(1);
            }
            '\'' if rust => char_literal_length(rest).unwrap_or(1),
            '"' | '\'' => string_length(rest, ch)?,
            '`' if is_typescript(self.language) => {
                self.open = Some(Open::Template);
                return Some(1);
            }
            '/' if is_typescript(self.language) && !divides(before) => regex_length(rest)?,
            '{' => {
                if let Some(depth) = self.substitutions.last_mut() {
                    *depth += 1;
                }
                before.push(ch);
                return Some(1);
            }
            '}' => {
                match self.substitutions.last_mut() {
                    Some(0) => {
                        self.substitutions.pop();
                        self.open = Some(Open::Template);
                    }
                    Some(depth) => *depth -= 1,
                    None => {}
                }
                before.push(ch);
                return Some(1);
            }
            _ => {
                before.push(ch);
                return Some(ch.len_utf8());
            }
        };
        before.push('s');
        Some(length)
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Bytes of the backslash at the start of `rest` and what it escapes.
fn escaped_length(rest: &str) -> usize {
    rest.chars().take(2).map(char::len_utf8).sum()
}

/// Whether a `/` after `before` divides, because a value ends there.
fn divides(before: &str) -> bool {
    let before = before.trim_end();
    let word = &before[before.trim_end_matches(is_word).len()..];
    let keyword = matches!(
        word,
        "return" | "typeof" | "case" | "in" | "of" | "void" | "delete" | "else" | "do" | "await"
    );
    !keyword && (!word.is_empty() || before.ends_with([')', ']', '}', '$']))
}

/// Bytes of the regular expression at the start of `rest`.
fn regex_length(rest: &str) -> Option<usize> {
    let (mut escaped, mut class) = (false, false);
    rest.char_indices().skip(1).find_map(|(index, ch)| {
        let ends = ch == '/' && !escaped && !class;
        if !escaped {
            class = match ch {
                '[' => true,
                ']' => false,
                _ => class,
            };
        }
        escaped = ch == '\\' && !escaped;
        ends.then_some(index + 1)
    })
}
