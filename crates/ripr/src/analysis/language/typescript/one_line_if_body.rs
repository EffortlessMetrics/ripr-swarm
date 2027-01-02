//! A braced `if` on one line, laid out over several lines (#23388).
//!
//! `if (n >= 50) { return n - 5; }` says the same as the guard over three
//! lines. The branch scan in [`super::classifier`] reads one statement per
//! line, so it gets the second layout and answers both alike. A body that only
//! calls (`if (n > 50) { warn(n); }`) stays one line, which the scan withholds:
//! nothing says that the call changes what a test sees (#23407).

use super::tests_extract::mask_comments_and_strings_text;

/// `line` as the lines `if (c) {`, the body, `}` and what follows, with an
/// `else { .. }` of the same line laid out the same way. `None` when `line` is
/// no `if` that opens and closes its own braces, or when its body only calls.
pub(super) fn laid_out(line: &str) -> Option<Vec<&str>> {
    let line = line.trim();
    let masked = mask_comments_and_strings_text(line);
    if masked.len() != line.len() {
        return None;
    }
    let condition = masked.strip_prefix("if")?.trim_start();
    let condition_start = masked.len() - condition.len();
    let condition_end = closing(&masked, condition_start, '(', ')')?;
    let after = masked.get(condition_end..)?;
    let open = condition_end + (after.len() - after.trim_start().len());
    let close = closing(&masked, open, '{', '}')?;
    if !leaves_or_writes(masked.get(open + 1..close - 1)?) {
        return None;
    }
    let mut lines = vec![line.get(..=open)?, line.get(open + 1..close - 1)?];
    let rest = masked.get(close..)?;
    let otherwise = rest
        .trim_start()
        .strip_prefix("else")
        .filter(|body| body.trim_start().starts_with('{'));
    let Some(body) = otherwise else {
        // `else return 2;` stays behind the brace, where the scan refuses it.
        if rest.trim_start().starts_with("else") {
            lines.push(line.get(close - 1..)?);
        } else {
            lines.push("}");
            lines.extend((!rest.trim().is_empty()).then(|| &line[close..]));
        }
        return Some(lines);
    };
    let else_open = masked.len() - body.trim_start().len();
    let else_close = closing(&masked, else_open, '{', '}')?;
    lines.extend(["} else {", line.get(else_open + 1..else_close - 1)?, "}"]);
    let rest = masked.get(else_close..)?;
    lines.extend((!rest.trim().is_empty()).then(|| &line[else_close..]));
    Some(lines)
}

/// True when a statement of `body` itself returns, throws, breaks, continues
/// or writes a name that it does not declare. What stands inside `(..)` or
/// `[..]`, such as a callback, does not count.
fn leaves_or_writes(body: &str) -> bool {
    let mut depth = 0usize;
    let mut own = String::new();
    for ch in body.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => own.push(ch),
            _ => {}
        }
    }
    own.split([';', '{', '}']).any(|statement| {
        let statement = statement.trim();
        let statement = statement.strip_prefix("else").unwrap_or(statement);
        let word = statement
            .trim_start()
            .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
            .next();
        match word {
            Some("return" | "throw" | "break" | "continue") => true,
            Some("const" | "let" | "var") => false,
            _ => statement.contains("++") || statement.contains("--") || assigns(statement),
        }
    })
}

/// True for a `=` that is no part of `==`, `!=`, `<=`, `>=` or `=>`.
fn assigns(statement: &str) -> bool {
    let bytes = statement.as_bytes();
    bytes.iter().enumerate().any(|(at, byte)| {
        let before = at.checked_sub(1).and_then(|at| bytes.get(at)).copied();
        *byte == b'='
            && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            && (!matches!(before, Some(b'=' | b'!' | b'<' | b'>'))
                || statement
                    .get(..at)
                    .is_some_and(|text| text.ends_with("<<") || text.ends_with(">>")))
    })
}

/// The offset after the bracket that closes the one at `start`.
fn closing(masked: &str, start: usize, open: char, close: char) -> Option<usize> {
    let text = masked.get(start..)?;
    if !text.starts_with(open) {
        return None;
    }
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(start + at + ch.len_utf8());
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "one_line_if_body/tests.rs"]
mod tests;
