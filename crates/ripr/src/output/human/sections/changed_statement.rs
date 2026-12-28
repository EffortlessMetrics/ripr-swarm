//! The whole changed statement for the `Changed behavior` line (#21212).
//!
//! One statement written over several lines becomes one finding per changed
//! line, so the line of the first one can read `if (`. The text is completed
//! from the other findings on the lines that follow, so it holds only lines
//! ripr analyzed; a statement whose next line has no finding ends with `…`.
//!
//! Joining two statements would be a false claim, so a line whose brackets
//! cannot be counted for certain (a comment, a regular expression, a template,
//! a prefixed or triple-quoted string or an unclosed quote) joins nothing, nor
//! does a line with `{` or `;` that leaves a bracket open. Only Python,
//! TypeScript and JavaScript lines are read: a Rust finding can hold part of
//! its line.

use crate::domain::Finding;
use std::fmt::Write as _;
use std::path::Path;

/// The changed lines a statement covers and its text on one line, or `None`
/// when `text` does not leave a bracket open, no finding continues it, or the
/// brackets of one of its lines cannot be counted.
pub(super) fn whole_statement(
    finding: &Finding,
    text: &str,
    findings: &[Finding],
) -> Option<(usize, usize, String)> {
    if finding.base_line.is_some() {
        return None;
    }
    let first = finding.probe.location.line;
    let syntax = Syntax::of(&finding.probe.location.file)?;
    let mut depth = open_brackets(text, syntax)?;
    if holds_statements(text, depth) {
        return None;
    }
    let mut joined = text.trim().to_string();
    let mut last = first;
    while depth > 0 {
        let mut texts = findings
            .iter()
            .filter(|other| continues(finding, other, last + 1))
            .map(line_text);
        let Some(line) = texts.next() else {
            break;
        };
        // Findings that quote different parts of one line do not give it.
        if texts.any(|other| other != line) {
            return None;
        }
        depth += open_brackets(line, syntax)?;
        if holds_statements(line, depth) {
            return None;
        }
        last += 1;
        let _ = write!(joined, " {line}");
    }
    if last == first || depth < 0 {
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

/// Whether an open bracket reaches past a line with a brace or a semicolon:
/// the lines after it can be the statements of a function passed to the call.
fn holds_statements(line: &str, depth: i32) -> bool {
    depth > 0 && line.contains(['{', ';'])
}

fn line_text(finding: &Finding) -> &str {
    let probe = &finding.probe;
    probe.after.as_deref().unwrap_or(&probe.expression).trim()
}

#[derive(Clone, Copy, PartialEq)]
enum Syntax {
    Python,
    Script,
}

impl Syntax {
    fn of(file: &Path) -> Option<Self> {
        match file.extension()?.to_str()? {
            "py" | "pyi" => Some(Self::Python),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::Script),
            _ => None,
        }
    }

    /// A character that, outside quotes, can start a comment, a regular
    /// expression or a template. Python's `/` only divides.
    fn uncountable(self, character: char) -> bool {
        match self {
            Self::Python => character == '#',
            Self::Script => matches!(character, '/' | '`'),
        }
    }
}

/// Round and square brackets `line` opens and does not close, leaving out
/// quoted text. Braces open a block, not a longer expression. `None` when the
/// line holds text whose brackets may not count.
fn open_brackets(line: &str, syntax: Syntax) -> Option<i32> {
    if line.contains("\"\"\"") || line.contains("'''") {
        return None;
    }
    let mut depth = 0;
    let mut previous: Option<char> = None;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for character in line.chars() {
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
        let before = previous.replace(character);
        match character {
            // `f"{d["("]}"` holds quotes of its own.
            '"' | '\'' if before.is_some_and(char::is_alphabetic) => return None,
            '"' | '\'' => quote = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if syntax.uncountable(character) => return None,
            _ => {}
        }
    }
    quote.is_none().then_some(depth)
}

#[cfg(test)]
mod tests;
