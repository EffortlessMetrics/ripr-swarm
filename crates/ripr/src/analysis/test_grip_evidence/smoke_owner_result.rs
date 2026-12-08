//! #17378: a smoke-only assertion on the owner's own call result counts as
//! propagation to the return sink for repo seams.
//!
//! `assert!(discount(500, 100).is_some())` reads the value `discount`
//! returns, so a predicate or return seam inside it reaches a result the
//! test checks; `ripr check` already reads that line as `propagate: yes`.
//! Repo seams treated every smoke-only oracle as unknown propagation, so
//! guided repair refused the case it is best placed to help with and named
//! an analyzer limit as the reason. The check stays loose: observation and
//! discrimination keep their weak grades, and only a probe method applied
//! directly to one owner call counts.

use super::super::rust_index::{FunctionSummary, OracleFact};
use super::super::seams::{RepoSeam, SeamKind};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::OracleKind;
use ra_ap_syntax::{AstNode, ast};

/// #17378: a smoke-only assertion applied directly to the owner's own call
/// result (`assert!(discount(500, 100).is_some())`) reads the returned value,
/// so the changed value reaches a result the test checks. The check is still
/// loose: observation and discrimination keep their weak grades, and the
/// repair route asks for the exact boundary assertion check names.
pub(super) fn smoke_reads_owner_result(
    seam: &RepoSeam,
    oracle: &OracleFact,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    let Some(owner) = owner_fn else {
        return false;
    };
    let shape = match seam.kind() {
        SeamKind::ReturnValue => true,
        SeamKind::PredicateBoundary => {
            condition_of_tail_if(&owner.body, owner.start_line, seam.display_line())
        }
        _ => false,
    };
    shape
        && oracle.kind == OracleKind::SmokeOnly
        && smoke_text_calls_owner(&oracle.text, &owner.name)
}

/// Whether `line` holds the condition of an `if` (or `else if`) that is the
/// owner body's tail expression, so the predicate selects the returned
/// value. A predicate in a statement `if`, a `match` or a body that does not
/// parse cleanly fails closed.
fn condition_of_tail_if(body: &str, start_line: usize, line: usize) -> bool {
    let Some(parse) = parse_clean_source_file(body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(ast::Expr::IfExpr(mut current)) = function
        .body()
        .and_then(|block| block.stmt_list())
        .and_then(|list| list.tail_expr())
    else {
        return false;
    };
    let Some(relative) = line.checked_sub(start_line) else {
        return false;
    };
    let line_of = |offset: usize| {
        body.get(..offset)
            .map_or(usize::MAX, |head| head.matches('\n').count())
    };
    loop {
        let Some(condition) = current.condition() else {
            return false;
        };
        let range = condition.syntax().text_range();
        let (first, last) = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        if (first..=last).contains(&relative) {
            return true;
        }
        match current.else_branch() {
            Some(ast::ElseBranch::IfExpr(next)) => current = next,
            _ => return false,
        }
    }
}

/// Whether a smoke assertion's text is `assert!(<path::>owner(..).<probe>())`
/// with one owner call whose result the probe method reads directly.
fn smoke_text_calls_owner(text: &str, owner: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(inner) = compact
        .strip_prefix("assert!(")
        .and_then(|rest| rest.strip_suffix(");").or_else(|| rest.strip_suffix(')')))
    else {
        return false;
    };
    let call = format!("{owner}(");
    let Some(at) = inner.find(&call) else {
        return false;
    };
    let before = &inner[..at];
    if !(before.is_empty() || before.ends_with("::")) || inner.matches(&call).count() != 1 {
        return false;
    }
    let after = &inner[at + call.len()..];
    let mut depth = 1usize;
    let mut close = None;
    for (offset, ch) in after.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    matches!(
        &after[close + 1..],
        ".is_some()" | ".is_none()" | ".is_ok()" | ".is_err()"
    )
}

#[cfg(test)]
mod tests;
