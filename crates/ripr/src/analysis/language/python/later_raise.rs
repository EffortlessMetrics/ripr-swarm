//! Whether a raise can follow a changed line inside its function (#17974).
//!
//! A `pytest.raises(E, match="...")` on an argument guard pins a raise that
//! ends the call before a later line runs. That later line (a plain local
//! assignment, a continuation line of a multi-line `return (...)`) falls back
//! to the `Predicate` family, which admits every observer, so the exact
//! exception pin used to credit it.
//!
//! [`no_raise_can_follow`] answers `true` only where the function text from
//! the changed statement to the end of the function holds nothing that can
//! raise in a way a message pin would read: no `raise`, `assert`, call,
//! subscript, division, `yield` or `await`. It gives no opinion (`false`,
//! the exception observer stays applicable) when:
//!
//! - the source does not parse or the line is outside every function;
//! - the changed statement sits inside a loop, a `try`, a `with` or a
//!   `match` (an earlier raise can follow it, or a handler or exit hook
//!   runs after it);
//! - any of the forms above appears at or after the changed statement, in a
//!   string or comment too (the scan reads text).
//!
//! Known limit: a property or operator overload that raises the pinned
//! message from a plain attribute read or arithmetic is not seen.

use super::module_parse::parse_module_shared;
use super::source_utils::SourceText;
use rustpython_parser::ast::{Mod, Ranged, Stmt};
use std::path::Path;

/// Whether nothing from the statement at `line` to the end of its function
/// can raise. `false` is "no opinion".
pub(super) fn no_raise_can_follow(source: &str, line: usize) -> bool {
    // The shared parse is read in place: one changed line reads a handful of
    // statements, so a copy of the whole tree per line is the cost (#20592).
    let Ok(module) = parse_module_shared(Path::new("<later-raise>"), source) else {
        return false;
    };
    let Mod::Module(module) = &*module else {
        return false;
    };
    let indexed = SourceText::new(source);
    let Some((start, end)) = scan_span(&module.body, &indexed, line, None) else {
        return false;
    };
    source
        .lines()
        .skip(start.saturating_sub(1))
        .take((end + 1).saturating_sub(start))
        .all(|text| !line_can_raise(text))
}

/// The first line of the simple statement or compound header holding `line`
/// and the last line of the innermost function around it.
fn scan_span(
    body: &[Stmt],
    source: &SourceText<'_>,
    line: usize,
    function_end: Option<usize>,
) -> Option<(usize, usize)> {
    let stmt = body.iter().find(|stmt| {
        (stmt_start_line(source, stmt)..=stmt_end_line(source, stmt)).contains(&line)
    })?;
    let first = stmt_start_line(source, stmt);
    let inner = |body: &[Stmt]| -> bool {
        body.first().zip(body.last()).is_some_and(|(head, tail)| {
            (stmt_start_line(source, head)..=stmt_end_line(source, tail)).contains(&line)
        })
    };
    match stmt {
        Stmt::FunctionDef(def) if inner(&def.body) => {
            scan_span(&def.body, source, line, Some(stmt_end_line(source, stmt)))
        }
        Stmt::AsyncFunctionDef(def) if inner(&def.body) => {
            scan_span(&def.body, source, line, Some(stmt_end_line(source, stmt)))
        }
        // A method: the class body is not a function, its methods are.
        Stmt::ClassDef(def) if inner(&def.body) => scan_span(&def.body, source, line, None),
        Stmt::If(branch) if inner(&branch.body) => {
            scan_span(&branch.body, source, line, function_end)
        }
        Stmt::If(branch) if inner(&branch.orelse) => {
            scan_span(&branch.orelse, source, line, function_end)
        }
        // A decorator, a default or a signature line of a definition, and
        // every body of a loop, `try`, `with` or `match`: no opinion.
        Stmt::FunctionDef(_)
        | Stmt::AsyncFunctionDef(_)
        | Stmt::ClassDef(_)
        | Stmt::For(_)
        | Stmt::AsyncFor(_)
        | Stmt::While(_)
        | Stmt::Try(_)
        | Stmt::TryStar(_)
        | Stmt::With(_)
        | Stmt::AsyncWith(_)
        | Stmt::Match(_) => None,
        _ => function_end.map(|end| (first, end)),
    }
}

/// Whether one source line holds a form that can raise.
fn line_can_raise(text: &str) -> bool {
    if text.contains(['[', '/', '%']) {
        return true;
    }
    if words(text).any(|word| matches!(word, "raise" | "assert" | "yield" | "await" | "del")) {
        return true;
    }
    // An unpacking target (`a, b = value`, `*rest, last = value`) raises
    // `ValueError` or `TypeError` when the value does not fit it.
    if unpacking_target(text) {
        return true;
    }
    // A call: `(` after a name that is not a keyword, or after `)` / `]`.
    text.match_indices('(').any(|(at, _)| {
        let head = text.get(..at).unwrap_or("").trim_end();
        if head.ends_with([')', ']']) {
            return true;
        }
        let name_start = head
            .trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_')
            .len();
        let name = head.get(name_start..).unwrap_or("");
        !name.is_empty() && !NON_CALL_KEYWORDS.contains(&name)
    })
}

/// Whether `text` assigns to more than one target at once: a `,` or `*`
/// left of the first assignment `=`. A comparison (`==`, `<=`, `>=`, `!=`),
/// a walrus and a keyword argument sit after an earlier `(`, which the call
/// check already reads, or are not followed by a plain `=`.
fn unpacking_target(text: &str) -> bool {
    // `a = 1; b, c = pair` holds two statements; each is read on its own.
    // The split skips a `;` inside quotes or brackets.
    super::guard_atoms::split_top_level(text, ";")
        .into_iter()
        .any(statement_unpacks)
}

/// [`unpacking_target`] for one simple statement.
fn statement_unpacks(text: &str) -> bool {
    let bytes = text.as_bytes();
    let assignment = (0..bytes.len()).find(|&at| {
        bytes[at] == b'='
            && bytes.get(at + 1) != Some(&b'=')
            && !matches!(
                at.checked_sub(1).and_then(|before| bytes.get(before)),
                Some(b'=' | b'<' | b'>' | b'!' | b':')
            )
    });
    assignment.is_some_and(|at| {
        // An augmented assignment (`total *= 2`) has one target.
        let augmented = at
            .checked_sub(1)
            .and_then(|before| bytes.get(before))
            .is_some_and(|byte| b"+-*/%&|^@".contains(byte));
        // A target that opens with `)` or `]` closes a target list spread
        // over earlier lines (`(\n    a,\n    b,\n) = pair`).
        !augmented
            && text.get(..at).is_some_and(|target| {
                // An annotation (`x: "A, B" = value`) is not part of the
                // target: read only what precedes a top-level `:`.
                let target = super::guard_atoms::split_top_level(target, ":")
                    .first()
                    .copied()
                    .unwrap_or(target);
                target.contains([',', '*']) || target.trim_start().starts_with([')', ']'])
            })
    })
}

/// Keywords a parenthesised expression can directly follow.
const NON_CALL_KEYWORDS: &[&str] = &[
    "return", "and", "or", "not", "in", "is", "if", "elif", "else", "lambda",
];

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
}

fn stmt_start_line(source: &SourceText<'_>, stmt: &Stmt) -> usize {
    source.line_for_offset(usize::from(stmt.start()))
}

fn stmt_end_line(source: &SourceText<'_>, stmt: &Stmt) -> usize {
    let offset = stmt.end().to_usize().saturating_sub(1);
    if offset < source.len() && !source.is_char_boundary(offset) {
        // Match the pre-index `source.get(..offset)` scan: a byte inside a
        // multibyte character yields no slice, so callers saw line 1.
        return 1;
    }
    source.line_for_offset(offset)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod line_index_tests;
