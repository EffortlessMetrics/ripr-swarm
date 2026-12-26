//! The next step for a text value written without quotes (#20604).
//!
//! `mode = fast` is a TOML syntax error, and the parser reports its own guess
//! at what the bare word was meant to be: `invalid boolean, expected `false``
//! for `fast`, `invalid float, expected `inf`` for `instant`, `invalid
//! mantissa` for `.ripr/s.toml`. None of those says what to do. When the
//! error sits on a bare word in a value position, one fixed line is added
//! that is true whatever the key takes. The line never echoes file text.

use super::{ConfigDiagnostic, raw_config_error};

/// The fixed next-step line. Also allowlisted for source-free summaries.
pub(super) const HINT: &str = "write a text value in double quotes, for example `\"value\"`; only `true`, `false` (lowercase) and numbers go without quotes";

/// Renders a TOML syntax error for `text`, adding [`HINT`] when the error
/// points at a bare word where a value belongs.
pub(super) fn parse_error(text: &str, error: toml::de::Error) -> Box<ConfigDiagnostic> {
    let bare_word = error
        .span()
        .is_some_and(|span| is_bare_word_value(text, span.start));
    let mut diagnostic = raw_config_error(error);
    if bare_word {
        // The parser's rendering ends with a newline; keep the hint on the
        // line directly under its reason, with no blank line between.
        if !diagnostic.message.ends_with('\n') {
            diagnostic.message.push('\n');
        }
        diagnostic.message.push_str(HINT);
    }
    diagnostic
}

/// Characters that end a bare token on either side.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '=' | ',' | '[' | ']' | '{' | '}' | '#' | '"' | '\'')
}

/// True when byte offset `at` lies in a token that starts like a word (a
/// letter, `_`, `.`, `/` or `~`), is not a keyword TOML itself accepts bare,
/// and directly follows `=`, `[` or `,` after a `=` on its line, outside any
/// quoted string or comment, so it is a value and not part of a string, a
/// key, a table header or a comment.
fn is_bare_word_value(text: &str, at: usize) -> bool {
    let Some(before) = text.get(..at) else {
        return false;
    };
    let Some(after) = text.get(at..) else {
        return false;
    };
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let line_before = &before[line_start..];
    let token_start = line_before.rfind(is_delimiter).map_or(0, |index| {
        index
            + line_before[index..]
                .chars()
                .next()
                .map_or(1, char::len_utf8)
    });
    let head = &line_before[token_start..];
    let tail_end = after.find(is_delimiter).unwrap_or(after.len());
    let token = format!("{head}{}", &after[..tail_end]);
    let lead = &line_before[..token_start];
    let Some(first) = token.chars().next() else {
        return false;
    };
    if !(first.is_alphabetic() || matches!(first, '_' | '.' | '/' | '~')) {
        return false;
    }
    if matches!(token.as_str(), "true" | "false" | "inf" | "nan") {
        return false;
    }
    // A value follows a `=` on its own line; `[analysis` with no closing
    // bracket is a broken header, not an array.
    if !lead.contains('=') || !outside_strings_and_comments(lead) {
        return false;
    }
    lead.trim_end().ends_with(['=', '[', ','])
}

/// True when the end of `lead` is neither inside a quoted string nor after a
/// `#` comment marker, so `["rust", python]` still counts and `"very fast`
/// does not.
fn outside_strings_and_comments(lead: &str) -> bool {
    let mut open: Option<char> = None;
    for c in lead.chars() {
        match (open, c) {
            (None, '#') => return false,
            (None, '"' | '\'') => open = Some(c),
            (Some(quote), c) if c == quote => open = None,
            _ => {}
        }
    }
    open.is_none()
}

#[cfg(test)]
mod tests;
