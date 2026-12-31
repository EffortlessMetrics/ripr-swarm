//! A braced `if` on one line, laid out over several lines (#23388).
//!
//! `if (n >= 50) { return n - 5; }` says the same as the guard over three
//! lines. The branch scan in [`super::classifier`] reads one statement per
//! line, so it gets the second layout and answers both alike.

use super::tests_extract::mask_comments_and_strings_text;

/// `line` as the lines `if (c) {`, the body, `}` and what follows, with an
/// `else { .. }` of the same line laid out the same way. `None` when `line` is
/// no `if` that opens and closes its own braces.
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
