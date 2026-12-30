//! Python lines that declare something instead of doing it (#21460).
//!
//! An import, a class or function header, a module-level or class-level
//! statement and the closing line of a statement stand above the code a reader
//! can write a test for. `Start here` uses this only between findings that tie
//! on every other key; no finding is hidden or reclassified by it.

use crate::domain::{Finding, LanguageId, ProbeFamily};

/// Starts of a header, which names something and runs no changed behavior
/// unless its body stands on the same line.
const HEADER_STARTS: [&str; 3] = ["class ", "def ", "async def "];

pub(super) fn is_python_declaration(finding: &Finding) -> bool {
    if finding.language != Some(LanguageId::Python) {
        return false;
    }
    let line = finding.probe.expression.trim_start();
    // The Python adapter writes one `owner_kind:` line per finding:
    // `module_function` is the module body, `class` a class body.
    let outside_a_function = finding.evidence.iter().any(|entry| {
        matches!(
            entry.as_str(),
            "owner_kind: module_function" | "owner_kind: class"
        )
    });
    outside_a_function
        || closes_a_header_or_call(line)
        || line.starts_with('@')
        || line.starts_with("import ")
        // `from e` closes a wrapped `raise`, and SQL text has a `from` too.
        || line.starts_with("from ") && line.contains(" import ")
        || HEADER_STARTS.iter().any(|start| line.starts_with(start))
            && after_header_colon(line).is_none_or(is_blank)
}

/// Whether `finding` sets a local that a changed `raise` below it in the same
/// function shows (`msg = "..."` above `raise TypeError(msg)`). The `raise`
/// names the check to write, so it comes first (#22250).
pub(super) fn feeds_a_changed_raise(finding: &Finding, others: &[&Finding]) -> bool {
    if finding.language != Some(LanguageId::Python) || finding.probe.owner.is_none() {
        return false;
    }
    let Some((name, _)) = finding.probe.expression.split_once('=') else {
        return false;
    };
    let name = name.trim();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    if name.is_empty() || !name.chars().all(is_word) {
        return false;
    }
    others.iter().any(|other| {
        other.is_candidate_actionable()
            && other.probe.family == ProbeFamily::ErrorPath
            && other.probe.owner == finding.probe.owner
            && other.probe.location.file == finding.probe.location.file
            && other.probe.location.line > finding.probe.location.line
            && other.probe.expression.trim_start().starts_with("raise ")
            && other
                .probe
                .expression
                .split(|ch| !is_word(ch))
                .any(|word| word == name)
    })
}

/// `)`, `),`, `):`, `) -> int:` or `) as name:`. In `) + 2`, `][:11]` or
/// `) as name: return 1` the line holds a part of the value (#21952).
fn closes_a_header_or_call(line: &str) -> bool {
    let rest = line.trim_start_matches([')', ']', '}']);
    if rest.len() == line.len() {
        return false;
    }
    let closed = rest.trim_start();
    is_blank(closed)
        || closed.strip_prefix(',').is_some_and(is_blank)
        || closed.strip_prefix(':').is_some_and(is_blank)
        || closed.strip_prefix("as ").is_some_and(|named| {
            let name = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.');
            let after = named.trim_start().trim_start_matches(name).trim_start();
            is_blank(after.strip_prefix([':', ',']).unwrap_or(after))
        })
        || closed.starts_with("->") && after_header_colon(closed).is_none_or(is_blank)
}

fn is_blank(text: &str) -> bool {
    let text = text.trim();
    text.is_empty() || text.starts_with('#')
}

/// The text after the colon that ends a header: the first one outside
/// brackets and strings. `None` when the header goes on below.
fn after_header_colon(line: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '#' => return None,
            ':' if depth == 0 => return line.get(at + 1..),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
