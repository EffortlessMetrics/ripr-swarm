//! The whole changed statement for the `Changed behavior` line (#21212).
//!
//! One statement written over several lines becomes one finding per changed
//! line, so the line of the first one can read `if (`. The text is completed
//! from the other findings on the lines that follow, so it holds only lines
//! ripr analyzed; a statement whose next line has no finding ends with `…`.

use crate::domain::Finding;
use std::fmt::Write as _;

/// The changed lines a statement covers and its text on one line, or `None`
/// when `text` does not leave a bracket open or no finding continues it.
pub(super) fn whole_statement(
    finding: &Finding,
    text: &str,
    findings: &[Finding],
) -> Option<(usize, usize, String)> {
    if finding.base_line.is_some() {
        return None;
    }
    let first = finding.probe.location.line;
    let mut depth = open_brackets(text);
    let mut joined = text.trim().to_string();
    let mut last = first;
    while depth > 0 {
        let Some(next) = findings
            .iter()
            .find(|other| continues(finding, other, last + 1))
        else {
            break;
        };
        let line = next
            .probe
            .after
            .as_deref()
            .unwrap_or(&next.probe.expression);
        depth += open_brackets(line);
        last += 1;
        let _ = write!(joined, " {}", line.trim());
    }
    if last == first {
        return None;
    }
    if depth > 0 {
        joined.push_str(" …");
    }
    Some((first, last, joined))
}

fn continues(finding: &Finding, other: &Finding, line: usize) -> bool {
    other.probe.location.line == line
        && other.base_line.is_none()
        && other.source_currentness == finding.source_currentness
        && other.probe.location.file == finding.probe.location.file
}

/// Round and square brackets `line` opens and does not close, leaving out
/// quoted text. Braces open a block, not a longer expression. An apostrophe
/// opens a quote only when the line has another one, so a Rust lifetime can
/// hide a bracket but never invent one.
fn open_brackets(line: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '`' => quote = Some(character),
            '\'' if line[index + 1..].contains('\'') => quote = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    depth
}

#[cfg(test)]
mod tests;
