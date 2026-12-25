//! RIPR-SPEC-0133: detect assertion-shaped owners (oracles).
//!
//! The R-I-P-R guidance presumes the changed owner is code *under* test. When
//! the changed owner is itself an assertion helper, advice like "add a
//! co-located test that observes the changed owner" asks for a test of the
//! oracle. This module detects that shape conservatively so
//! `decision::recommended_next_step` can reframe the guidance; it never
//! changes the exposure class.
//!
//! The rule is explainable in one sentence (see
//! `crate::domain::ASSERTION_SHAPED_OWNER_REASON`): the owner's body contains
//! at least one assert-family macro (`assert!`, `assert_eq!`, `assert_ne!`,
//! `debug_assert!`, `debug_assert_eq!`, `debug_assert_ne!`) or `.expect(`
//! call, every non-declaration, non-control statement in the body is one of
//! those, and no non-test function in the index calls it.
//!
//! Fail-closed on purpose: any unrecognized statement, and any non-test caller
//! (even a bare-name token coincidence), disqualifies the owner. Under-emit is
//! preferred over over-emit.
//!
//! Caller test-ness reuses the shared production-function predicate
//! (`!is_test && !is_test_file(file)`, as in
//! `test_grip_evidence::related_tests::context`): a caller located under
//! `tests/` counts as a test caller even when it is a plain helper fn without
//! `#[test]`. A plain helper inside a `#[cfg(test)]` module in a `src/` file
//! is NOT visible to this predicate (the index marks test-ness by attribute
//! only), so such a caller still blocks the reframe — the fail-closed
//! direction.

use super::super::rust_index::{FunctionSummary, RustIndex, is_test_file};

/// Assert-family macros in scope for RIPR-SPEC-0133. `assert_matches!` and
/// snapshot macros are deliberately excluded: a body using them leaves an
/// unrecognized statement, which keeps the detection fail-closed.
const ASSERT_FAMILY_MACROS: [&str; 6] = [
    "assert!(",
    "assert_eq!(",
    "assert_ne!(",
    "debug_assert!(",
    "debug_assert_eq!(",
    "debug_assert_ne!(",
];

pub(in crate::analysis) fn is_assertion_shaped_owner(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    body_is_assertion_dominated(&owner.body) && !has_non_test_caller(owner, index)
}

/// A non-test caller is any function in the index (other than the owner
/// itself) that the shared production-function predicate counts as production
/// (`!is_test && !is_test_file(file)`) and whose call facts mention the
/// owner's bare name. Bare-name matching can collide with a different
/// same-named function, but a collision only *blocks* the oracle reframe —
/// the fail-closed direction.
fn has_non_test_caller(owner: &FunctionSummary, index: &RustIndex) -> bool {
    index.functions().iter().any(|function| {
        !function.source_role.is_evidence_role()
            && !is_test_file(&function.file)
            && function.id != owner.id
            && function.calls.iter().any(|call| call.name == owner.name)
    })
}

/// Dominance rule: at least one assert-family statement, and zero statements
/// that are neither declarations (`let`), control flow, structure, nor
/// assert-family calls.
///
/// Statements are accumulated line-by-line until a line ends with `;`, `{`, or
/// `}` (or closes a block). There is no paren-depth tracking: a multi-line
/// statement simply keeps accumulating, and the joined text is classified as a
/// whole, so char literals like `'('` cannot skew the scan. A statement the
/// scanner cannot recognize counts as `Other` and blocks the detection —
/// fail-closed. A single-line compound statement (a block that opens and
/// closes on the same line, e.g. `if cond { side_effect(); }`) is classified
/// by its inner fragments so a non-assert call cannot hide inside a control
/// header.
fn body_is_assertion_dominated(body: &str) -> bool {
    let (assert_statements, other_statements) = count_assert_and_other_statements(body);
    assert_statements >= 1 && other_statements == 0
}

fn count_assert_and_other_statements(body: &str) -> (usize, usize) {
    let mut assert_statements = 0usize;
    let mut other_statements = 0usize;
    let mut statement = String::new();
    // Block-comment nesting and raw strings carry across lines (#3234): the
    // stripper runs per line, so a `/*` or `r#"…` opened on an earlier line
    // must still suppress the assertion-shaped text it spans.
    let mut block_comment_depth = 0usize;
    let mut raw_string_hashes: Option<usize> = None;

    for raw_line in body.lines() {
        let line =
            strip_comments_and_strings(raw_line, &mut block_comment_depth, &mut raw_string_hashes);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !statement.is_empty() {
            statement.push(' ');
        }
        statement.push_str(trimmed);

        let completes = trimmed.ends_with(';')
            || trimmed.ends_with('{')
            || trimmed.ends_with('}')
            || trimmed.starts_with('}');
        if completes {
            record_statement(&statement, &mut assert_statements, &mut other_statements);
            statement.clear();
        }
    }
    if !statement.is_empty() {
        record_statement(&statement, &mut assert_statements, &mut other_statements);
    }

    (assert_statements, other_statements)
}

fn record_statement(statement: &str, assert_statements: &mut usize, other_statements: &mut usize) {
    match classify_statement(statement) {
        StatementKind::Assert => *assert_statements += 1,
        StatementKind::Other => *other_statements += 1,
        StatementKind::Ignorable => {}
    }
}

enum StatementKind {
    Assert,
    Other,
    Ignorable,
}

fn strip_fn_modifiers(mut rest: &str) -> &str {
    loop {
        let stripped = rest
            .strip_prefix("pub(crate) ")
            .or_else(|| rest.strip_prefix("pub "))
            .or_else(|| rest.strip_prefix("async "))
            .or_else(|| rest.strip_prefix("unsafe "))
            .or_else(|| rest.strip_prefix("const "));
        match stripped {
            Some(next) => rest = next,
            None => break,
        }
    }
    rest
}

/// A one-line `fn … { … }` item is accumulated as a single statement; classify
/// only the braced body instead of treating the signature as ignorable after a
/// whole-text assert match (#11546).
fn classify_inline_fn_body(statement: &str) -> Option<StatementKind> {
    let rest = strip_fn_modifiers(statement);
    if !rest.starts_with("fn ") || !rest.contains('{') || !rest.ends_with('}') {
        return None;
    }
    let open = rest.find('{')?;
    let close = rest.rfind('}')?;
    if open >= close {
        return None;
    }
    let (assert_statements, other_statements) =
        count_assert_and_other_in_braced_body(&rest[open + 1..close]);
    Some(if other_statements > 0 {
        StatementKind::Other
    } else if assert_statements >= 1 {
        StatementKind::Assert
    } else {
        StatementKind::Ignorable
    })
}

/// Statement boundaries inside a one-line `{ … }` fn body: split on `;` before
/// treating a trailing `}` as completion, so `assert!(…); if … { … }` is not one
/// assert-dominated statement (#11546).
fn count_assert_and_other_in_braced_body(inner: &str) -> (usize, usize) {
    let mut assert_statements = 0usize;
    let mut other_statements = 0usize;
    let mut rest = inner.trim();
    while let Some(pos) = rest.find(';') {
        let statement = rest[..=pos].trim();
        if !statement.is_empty() {
            record_statement(statement, &mut assert_statements, &mut other_statements);
        }
        rest = rest[pos + 1..].trim_start();
    }
    if !rest.is_empty() {
        record_statement(rest, &mut assert_statements, &mut other_statements);
    }
    (assert_statements, other_statements)
}

fn classify_statement(statement: &str) -> StatementKind {
    if let Some(kind) = classify_compound_statement(statement) {
        return kind;
    }
    if let Some(kind) = classify_inline_fn_body(statement) {
        return kind;
    }
    if contains_assert_family_call(statement) {
        return StatementKind::Assert;
    }
    let rest = strip_fn_modifiers(statement);
    // The enclosing `fn` signature, declarations, and control-flow headers do
    // not count for or against dominance.
    let ignorable = rest.starts_with("fn ")
        || rest.starts_with("let ")
        || rest.starts_with('}')
        || rest.starts_with('#')
        || CONTROL_PREFIXES
            .iter()
            .any(|prefix| rest.starts_with(prefix));
    if ignorable {
        StatementKind::Ignorable
    } else {
        StatementKind::Other
    }
}

// Every entry carries its word boundary (trailing space or the structural
// `}`): a boundary-less "else" would also match `elsewhere(...)` and
// "loop" would match `loopback(...)`, wrongly ignoring real calls
// (#2170 review).
const CONTROL_PREFIXES: [&str; 7] = ["for ", "if ", "else ", "match ", "while ", "loop ", "}"];

/// Classify a single-line compound statement (block opens and closes within
/// the accumulated statement, e.g. `if cond { side_effect(); }`) by its inner
/// fragments. Returns `None` for statements that are not single-line
/// compounds. Inner fragments must all be empty, declarations, control
/// keywords, or assert-family calls; anything else is `Other` — a side effect
/// must not hide inside a control header. Fail-closed: match arms like
/// `_ => {}` are not control-headed and fall through to the caller, which
/// counts them as `Other`.
fn classify_compound_statement(statement: &str) -> Option<StatementKind> {
    let control_headed = CONTROL_PREFIXES
        .iter()
        .any(|prefix| statement.starts_with(prefix));
    if !control_headed || !statement.contains('{') || !statement.ends_with('}') {
        return None;
    }
    let open = statement.find('{')? + 1;
    let close = statement.rfind('}')?;
    if open >= close {
        return Some(StatementKind::Ignorable);
    }
    let inner = &statement[open..close];
    let mut saw_assert = false;
    for fragment in inner.split([';', '{', '}']) {
        let fragment = fragment.trim();
        if fragment.is_empty() || fragment == "else" || fragment.starts_with("let ") {
            continue;
        }
        if contains_assert_family_call(fragment) {
            saw_assert = true;
            continue;
        }
        return Some(StatementKind::Other);
    }
    Some(if saw_assert {
        StatementKind::Assert
    } else {
        StatementKind::Ignorable
    })
}

fn contains_assert_family_call(text: &str) -> bool {
    ASSERT_FAMILY_MACROS
        .iter()
        .any(|needle| contains_word_call(text, needle))
        || contains_expect_as_assert(text)
}

/// `.expect(` counts only for setup-style unwraps (`let` bindings or a direct
/// `receiver.expect(`), not for tail value expressions like
/// `x.checked_add(2).expect("overflow")` (#11546).
fn contains_expect_as_assert(text: &str) -> bool {
    if !text.contains(".expect(") {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.starts_with("let ") {
        return true;
    }
    let Some(pos) = trimmed.find(".expect(") else {
        return false;
    };
    let prefix = &trimmed[..pos];
    !prefix.contains('.')
}

/// Word-boundary match so `my_assert!(` does not count as `assert!(`. The
/// `debug_assert*` needles match at their own start; the `_` before `assert!(`
/// inside them correctly fails the boundary for the shorter needle.
fn contains_word_call(text: &str, needle: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(needle) {
        let index = start + pos;
        let boundary = index == 0
            || !text[..index]
                .chars()
                .last()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
        if boundary {
            return true;
        }
        start = index + 1;
    }
    false
}

/// Blank out `//` comments and string-literal contents so an assertion
/// mentioned in prose (a comment, or a failure message naming another macro)
/// does not count as a statement.
/// Strip line comments, block comments, and string literals from one line of
/// a function body, replacing suppressed text with spaces so the line's
/// statement-completion shape survives.
///
/// `block_comment_depth` is threaded by the caller across lines (#3234):
/// a `/*` opened on an earlier line suppresses every line it spans, Rust's
/// nested block comments are tracked by depth, and an unterminated comment
/// or string stays suppressed — the conservative direction, so malformed
/// text cannot invent assertion evidence.
///
/// `raw_string_hashes` threads open raw strings (#3245 review): inside
/// `r#"..."#` the embedded `"` does not close the string and `/*` is
/// content, not a comment opener, so quote/comment scanning resumes only
/// after the matching `"###…` close.
fn strip_comments_and_strings(
    line: &str,
    block_comment_depth: &mut usize,
    raw_string_hashes: &mut Option<usize>,
) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if let Some(hashes) = *raw_string_hashes {
            // Raw-string content: only `"` followed by exactly `hashes`
            // '#'s closes it; anything else — quotes, `/*`, newlines — is
            // content.
            if ch == '"' {
                let mut seen = 0usize;
                while seen < hashes && chars.peek().is_some_and(|next| *next == '#') {
                    let _ = chars.next();
                    seen += 1;
                }
                if seen == hashes {
                    *raw_string_hashes = None;
                }
            }
            out.push(' ');
            continue;
        }
        if *block_comment_depth > 0 {
            match (ch, chars.peek().copied()) {
                ('*', Some('/')) => {
                    let _ = chars.next();
                    *block_comment_depth -= 1;
                }
                ('/', Some('*')) => {
                    let _ = chars.next();
                    *block_comment_depth += 1;
                }
                _ => {}
            }
            out.push(' ');
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                out.push('"');
                continue;
            }
            out.push(' ');
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|next| *next == '/') {
            break;
        }
        if ch == '/' && chars.peek().is_some_and(|next| *next == '*') {
            let _ = chars.next();
            *block_comment_depth += 1;
            out.push(' ');
            out.push(' ');
            continue;
        }
        if ch == 'r' {
            // Raw-string opener candidate: `r`, zero or more `#`, then `"`.
            // A raw identifier (`r#match`) has an identifier char after the
            // hashes, not a quote, and falls through as plain code.
            let mut hashes = 0usize;
            while chars.peek().is_some_and(|next| *next == '#') {
                let _ = chars.next();
                hashes += 1;
            }
            if chars.peek().is_some_and(|next| *next == '"') {
                let _ = chars.next();
                *raw_string_hashes = Some(hashes);
                out.push(' ');
                continue;
            }
            out.push(ch);
            for _ in 0..hashes {
                out.push('#');
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests;
