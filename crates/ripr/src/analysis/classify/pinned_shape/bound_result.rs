//! Exact pins on an owner's result that a test first binds or reaches through a
//! receiver: `let (a, at, b) = set.owner(1); assert_eq!(*at, 2); ..` and
//! `assert_eq!(set.owner(1), 2)`.
//!
//! The textual whole-call reading in the parent module starts at the owner's
//! name, so it misses both. This one only feeds the same withholding rule.

use super::{bound_names, degenerate_input, path_ident};
use crate::analysis::classify::gap_admission::is_ignored;
use crate::analysis::classify::reveal::assertion_comparison_operands;
use crate::analysis::facts::TestFact;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{OracleKind, OracleStrength};
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasArgList};

/// Whether `test` pins the result of one direct `owner(..)` or
/// `receiver.owner(..)` call exactly: the call is a whole `assert_eq!` operand,
/// or a top-level `let` binds it and every bound name is read by an exact
/// top-level `assert_eq!`, at least one of them whole. A part the test drops
/// (`_`) or never checks keeps the gap, because the change may show only there.
pub(super) fn pins_bound_result(test: &TestFact, owner: &str) -> bool {
    if is_ignored(test)
        || test
            .attrs
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(test.body.as_str()))
            .any(|text| text.contains("should_panic"))
    {
        return false;
    }
    let Some(statements) = straight_line_statements(&test.body) else {
        return false;
    };
    let pins: Vec<(usize, [ast::Expr; 2])> = statements
        .iter()
        .enumerate()
        .filter_map(|(at, statement)| Some((at, exact_operands(test, statement)?)))
        .collect();
    let direct = pins.iter().any(|(at, [left, right])| {
        [(left, right), (right, left)]
            .into_iter()
            .any(|(call, other)| {
                calls_owner_on_a_real_input(&unwrapped(call.clone()), owner, &statements[..*at])
                    && !names_owner(other.syntax(), owner)
            })
    });
    direct
        || statements.iter().enumerate().any(|(at, statement)| {
            let ast::Stmt::LetStmt(binding) = statement else {
                return false;
            };
            let (Some(pattern), Some(initializer)) = (binding.pat(), binding.initializer()) else {
                return false;
            };
            if !calls_owner_on_a_real_input(&initializer, owner, &statements[..at]) {
                return false;
            }
            let names = match &pattern {
                ast::Pat::IdentPat(_) => bound_names(pattern.syntax()),
                ast::Pat::TuplePat(tuple)
                    if tuple
                        .fields()
                        .all(|field| matches!(field, ast::Pat::IdentPat(_))) =>
                {
                    bound_names(pattern.syntax())
                }
                _ => return false,
            };
            let rebound = statements[at + 1..].iter().any(|later| {
                matches!(later, ast::Stmt::LetStmt(later) if later.pat().is_some_and(|pat| {
                    bound_names(pat.syntax()).iter().any(|name| names.contains(name))
                }))
            });
            let later = || pins.iter().filter(|(pin, _)| *pin > at);
            !names.is_empty()
                && !rebound
                && names.iter().all(|name| {
                    later().any(|(_, sides)| {
                        sides
                            .iter()
                            .any(|side| root_name(side.clone()).as_ref() == Some(name))
                    })
                })
                && names.iter().any(|name| {
                    later().any(|(_, sides)| {
                        sides
                            .iter()
                            .any(|side| path_ident(&unwrapped(side.clone())).as_ref() == Some(name))
                    })
                })
        })
}

/// The test body's own statements, or `None` when one of them may leave early
/// or the body does not parse. A trailing `assert_eq!(..)` with no semicolon is
/// the block's tail and is not read here, so it keeps the gap.
fn straight_line_statements(test_body: &str) -> Option<Vec<ast::Stmt>> {
    let list = parse_clean_source_file(test_body)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    let statements: Vec<ast::Stmt> = list.statements().collect();
    (!statements
        .iter()
        .any(|statement| super::has_other_exit(statement.syntax())))
    .then_some(statements)
}

/// The operands of a statement that is one of the test's strong exact
/// `assert_eq!` checks.
fn exact_operands(test: &TestFact, statement: &ast::Stmt) -> Option<[ast::Expr; 2]> {
    let squash = |text: &str| -> String {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .trim_end_matches(';')
            .to_string()
    };
    let wanted = squash(&statement.syntax().text().to_string());
    let assertion = test.assertions.iter().find(|assertion| {
        assertion.strength == OracleStrength::Strong
            && assertion.kind == OracleKind::ExactValue
            && assertion.text.trim_start().starts_with("assert_eq!")
            && squash(&assertion.text) == wanted
    })?;
    let [left, right] = assertion_comparison_operands(&assertion.text)?;
    Some([parse_expression(left)?, parse_expression(right)?])
}

fn parse_expression(text: &str) -> Option<ast::Expr> {
    parse_clean_source_file(&format!("fn operand() {{ let _ = {text}; }}"))?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()
}

/// `&x`, `*x` and `(x)` read the whole of `x`.
fn unwrapped(mut expr: ast::Expr) -> ast::Expr {
    loop {
        let inner = match &expr {
            ast::Expr::RefExpr(reference) => reference.expr(),
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
                prefix.expr()
            }
            _ => None,
        };
        match inner {
            Some(inner) => expr = inner,
            None => return expr,
        }
    }
}

/// The local an operand reads through methods, fields and indexing.
fn root_name(expr: ast::Expr) -> Option<String> {
    let mut expr = unwrapped(expr);
    loop {
        let inner = match &expr {
            ast::Expr::MethodCallExpr(call) => call.receiver(),
            ast::Expr::FieldExpr(field) => field.expr(),
            ast::Expr::IndexExpr(index) => index.base(),
            _ => return path_ident(&expr),
        };
        expr = unwrapped(inner?);
    }
}

/// `owner(..)`, `Path::owner(..)` or `local.owner(..)` whose arguments, and
/// whose receiver's own `let`, are not an empty or zero input. A receiver built
/// anywhere else is unread, so it does not count.
fn calls_owner_on_a_real_input(expr: &ast::Expr, owner: &str, before: &[ast::Stmt]) -> bool {
    let arguments = |list: Option<ast::ArgList>| {
        list.is_some_and(|list| !degenerate_input(&list.syntax().text().to_string()))
    };
    match expr {
        ast::Expr::CallExpr(call) => {
            let named = match call.expr() {
                Some(ast::Expr::PathExpr(path)) => path
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| name.text() == owner),
                _ => false,
            };
            named && arguments(call.arg_list())
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| name.text() == owner)
                && arguments(call.arg_list())
                && call
                    .receiver()
                    .and_then(|receiver| path_ident(&receiver))
                    .is_some_and(|receiver| {
                        before
                            .iter()
                            .rev()
                            .find_map(|statement| match statement {
                                ast::Stmt::LetStmt(binding)
                                    if binding.pat().is_some_and(|pat| {
                                        bound_names(pat.syntax()).contains(&receiver)
                                    }) =>
                                {
                                    Some(binding.initializer().is_some_and(|value| {
                                        !degenerate_input(&value.syntax().text().to_string())
                                    }))
                                }
                                _ => None,
                            })
                            .unwrap_or(false)
                    })
        }
        _ => false,
    }
}

fn names_owner(node: &SyntaxNode, owner: &str) -> bool {
    node.descendants()
        .filter_map(ast::NameRef::cast)
        .any(|name| name.text() == owner)
}
