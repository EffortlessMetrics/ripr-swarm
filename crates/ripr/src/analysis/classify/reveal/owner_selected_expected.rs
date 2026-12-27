//! Expected operands that may hold the changed owner's own value although
//! the existing self-computed readings pass them (#17876).
//!
//! `assert_eq!(owner(n), want)` compares the owner with itself when `want`
//! can be the owner's result. Two shapes slipped past the readings in the
//! parent module, which judge a name only through its one readable `let`
//! and treat any extra term beside the owner call as an independent value:
//!
//! - the expected value picks the owner's result on one path
//!   (`if want == 0 { want } else { owner(n) }`), where the extra terms only
//!   choose between values;
//! - the expected name has no single readable binding (an rstest `#[case]`
//!   parameter or an earlier `let` shadowed by `let want = owner(n);`), so
//!   the reader returned nothing and the assertion kept its strength.
//!
//! Both answers only cap an assertion's strength; neither grants credit.

use super::{calls_owner, contains_as_whole_word};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasLoopBody, HasName},
};

/// Whether `value` calls the owner under a branch (`if`, `match`): the owner
/// call can then be the whole value on one path, whatever else the
/// expression names. A straight-line value (`owner(2) * 2`) is left to the
/// term comparison in the parent module.
pub(super) fn selects_owner_value_on_a_branch(value: &str, owner: &str, free_owner: bool) -> bool {
    let masked = mask_comments_and_strings(value);
    calls_owner(&masked, owner, free_owner)
        && ["if", "match"]
            .iter()
            .any(|keyword| contains_as_whole_word(&masked, keyword))
}

/// Whether the plain identifier `expected` is bound or assigned somewhere in
/// the test function `test_body` from an expression that calls the owner: a
/// `let` or `let .. else` pattern, an `if let` / `while let` pattern, a `for`
/// pattern, a `match` arm pattern, or an assignment to the name.
///
/// The caller asks only when the single-binding reader could not read the
/// name, so any such binding may be the one the assertion sees.
pub(super) fn unread_name_bound_from_owner(
    test_body: &str,
    expected: &str,
    owner: &str,
    free_owner: bool,
) -> bool {
    let expected = expected.trim();
    let is_identifier = expected
        .bytes()
        .all(|byte| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_')
        && expected
            .bytes()
            .next()
            .is_some_and(|byte| (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_');
    if !is_identifier || expected == owner {
        return false;
    }
    let Some(parse) = parse_clean_source_file_memoized(test_body) else {
        return false;
    };
    let Some(body) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
    else {
        return false;
    };
    let calls = |expression: Option<ast::Expr>| {
        expression.is_some_and(|expression| {
            calls_owner(
                &mask_comments_and_strings(&expression.syntax().text().to_string()),
                owner,
                free_owner,
            )
        })
    };
    body.syntax().descendants().any(|node| {
        if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            return pattern
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == expected)
                && calls(pattern_source(&pattern));
        }
        ast::BinExpr::cast(node).is_some_and(|assignment| {
            matches!(assignment.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && assignment
                    .lhs()
                    .is_some_and(|place| place.syntax().text().to_string().trim() == expected)
                && calls(assignment.rhs())
        })
    })
}

/// The expression whose value `pattern` destructures: the nearest enclosing
/// `let` initializer, `if let` / `while let` scrutinee, `for` iterable or
/// `match` scrutinee. A closure or function parameter has none.
fn pattern_source(pattern: &ast::IdentPat) -> Option<ast::Expr> {
    for ancestor in pattern.syntax().ancestors().skip(1) {
        match ancestor.kind() {
            SyntaxKind::LET_STMT => return ast::LetStmt::cast(ancestor)?.initializer(),
            SyntaxKind::LET_EXPR => return ast::LetExpr::cast(ancestor)?.expr(),
            SyntaxKind::FOR_EXPR => {
                let for_loop = ast::ForExpr::cast(ancestor)?;
                // The pattern, not a binding inside the loop body.
                let in_body = for_loop.loop_body().is_some_and(|body| {
                    body.syntax()
                        .text_range()
                        .contains_range(pattern.syntax().text_range())
                });
                if !in_body {
                    return for_loop.iterable();
                }
            }
            SyntaxKind::MATCH_ARM => {
                let arm = ast::MatchArm::cast(ancestor.clone())?;
                let in_pattern = arm.pat().is_some_and(|arm_pattern| {
                    arm_pattern
                        .syntax()
                        .text_range()
                        .contains_range(pattern.syntax().text_range())
                });
                if in_pattern {
                    return ancestor
                        .ancestors()
                        .find_map(ast::MatchExpr::cast)
                        .and_then(|matched| matched.expr());
                }
            }
            SyntaxKind::PARAM | SyntaxKind::CLOSURE_EXPR | SyntaxKind::FN => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
