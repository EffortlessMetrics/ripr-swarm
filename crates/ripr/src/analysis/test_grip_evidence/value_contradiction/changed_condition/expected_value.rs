//! The value that a test expects of a call, beside the literal that a branch
//! of the changed `if` returns.
//!
//! The owner may do more than the fold evaluates (`name.chars().next()`). The
//! branch that one version takes is often a plain value though, and a test
//! that expects that very value passes on that version.

use super::{
    TestSummary, early_return, owner_calls, returned_condition, split_arguments, table_runs,
};
use crate::analysis::classify::{are_one_literal, are_two_literals, equality_condition_operands};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasName};

/// The literal that each side of an `if` returns, when it is one.
pub(super) struct Branches {
    /// When the condition holds.
    pub(super) taken: Option<String>,
    /// When it does not: the `else`, or what follows `if c { return x; }`.
    pub(super) passed: Option<String>,
}

/// The branches of the `if` in `function` whose condition starts at `start`.
pub(super) fn literal_branches(function: &str, start: usize) -> Option<Branches> {
    let parse = parse_clean_source_file_memoized(function)?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    // A returned condition is its own result.
    if returned_condition(&owner)
        .is_some_and(|tail| usize::from(tail.syntax().text_range().start()) == start)
    {
        return Some(Branches {
            taken: Some("true".to_string()),
            passed: Some("false".to_string()),
        });
    }
    let branch = owner
        .syntax()
        .descendants()
        .filter_map(ast::IfExpr::cast)
        .find(|branch| {
            branch
                .condition()
                .is_some_and(|own| usize::from(own.syntax().text_range().start()) == start)
        })?;
    let is_result = owner
        .body()
        .and_then(|body| body.tail_expr())
        .is_some_and(|tail| tail.syntax() == branch.syntax());
    let returned = |block: ast::BlockExpr| {
        let list = block.stmt_list()?;
        let mut statements = list.statements();
        let only = match (statements.next(), statements.next(), list.tail_expr()) {
            (Some(ast::Stmt::ExprStmt(only)), None, None) => only.expr()?,
            (None, None, Some(tail)) => tail,
            _ => return None,
        };
        match only {
            ast::Expr::ReturnExpr(returned) => returned.expr(),
            _ if is_result && list.tail_expr().is_some() => Some(only),
            _ => None,
        }
        .map(|value| value.syntax().text().to_string())
    };
    Some(Branches {
        taken: branch.then_branch().and_then(returned),
        passed: match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => returned(block),
            Some(_) => None,
            None => owner
                .body()
                .and_then(|body| body.stmt_list())
                .filter(|list| {
                    list.statements().last().is_some_and(|last| {
                        matches!(&last, ast::Stmt::ExprStmt(only)
                            if only.expr().is_some_and(|only| only.syntax() == branch.syntax()))
                            && early_return(&last).is_some()
                    })
                })
                .and_then(|list| list.tail_expr())
                .map(|value| value.syntax().text().to_string()),
        },
    })
}

/// What `test` expects of the call of `owner` with `arguments` in each of its
/// `runs`, from the checks of that bare call or of the local that holds it:
/// `assert_eq!(call, v)`, `assert!(call == v)`, `assert!(call)`, or `if call != v { return
/// Err(..) }` in the test itself, each position of two tuples on its own. `None` when no check is on it, or when two
/// expect different texts.
pub(super) fn expected_of_runs(
    test: &TestSummary,
    owner: &str,
    arguments: &[String],
    runs: usize,
) -> Option<Vec<String>> {
    let mut expected = asserted_values(test.body.as_str(), owner, arguments)?.into_iter();
    let first = expected.next()?;
    if expected.any(|other| other != first) {
        return None;
    }
    let mut values = table_runs(test, &[first])?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if values.len() == 1 {
        values = vec![values.pop()?; runs];
    }
    (values.len() == runs).then_some(values)
}

fn asserted_values(body: &str, owner: &str, arguments: &[String]) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(body)?;
    let tree = parse.tree();
    let held = local_holding(tree.syntax(), owner, arguments);
    let is_result = |operand: &str| {
        is_call_of(operand, owner, arguments) || held.as_deref() == Some(operand.trim())
    };
    let mut values = Vec::new();
    for node in tree.syntax().descendants() {
        let operands = if let Some(call) = ast::MacroCall::cast(node.clone()) {
            let name = call
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string());
            match name.as_deref() {
                Some("assert_eq" | "debug_assert_eq") => {
                    let tokens = call.token_tree()?.syntax().text().to_string();
                    let inside = tokens.get(1..tokens.len().checked_sub(1)?)?;
                    let operands = split_arguments(inside);
                    let [left, right, ..] = operands.as_slice() else {
                        continue;
                    };
                    [left.clone(), right.clone()]
                }
                Some("assert") => {
                    match equality_condition_operands(&format!("{};", call.syntax().text())) {
                        Some(operands) => operands,
                        None => {
                            // `assert!(call)` and `assert!(!call)`.
                            let tokens = call.token_tree()?.syntax().text().to_string();
                            let inside = tokens.get(1..tokens.len().checked_sub(1)?)?;
                            let Some(condition) = split_arguments(inside).into_iter().next() else {
                                continue;
                            };
                            let condition = condition.trim();
                            match condition.strip_prefix('!') {
                                Some(refused) => [refused.to_string(), "false".to_string()],
                                None => [condition.to_string(), "true".to_string()],
                            }
                        }
                    }
                }
                _ => continue,
            }
        } else if let Some(guard) = ast::IfExpr::cast(node) {
            match equality_condition_operands(&guard.syntax().text().to_string()) {
                Some(operands) if leaves_the_test(&guard) => operands,
                _ => continue,
            }
        } else {
            continue;
        };
        for [left, right] in compared_pairs(operands) {
            for (actual, expected) in [(&left, &right), (&right, &left)] {
                if is_result(actual) {
                    values.push(expected.trim().to_string());
                }
            }
        }
    }
    Some(values)
}

/// The values that a comparison of `left` and `right` compares: each position
/// of two tuples, `(f(1), f(2))` and `(3, 4)`, or the two sides themselves.
fn compared_pairs([left, right]: [String; 2]) -> Vec<[String; 2]> {
    let positions = |side: &str| {
        let inside = side.trim().strip_prefix('(')?.strip_suffix(')')?;
        let parts = split_arguments(inside);
        (parts.len() > 1).then_some(parts)
    };
    match (positions(&left), positions(&right)) {
        (Some(lefts), Some(rights)) if lefts.len() == rights.len() => lefts
            .into_iter()
            .zip(rights)
            .map(|(left, right)| [left, right])
            .collect(),
        _ => vec![[left, right]],
    }
}

/// Whether a `return` in `guard` ends the test: not a closure, an `async`
/// block or a function inside it, whose result the test may drop.
fn leaves_the_test(guard: &ast::IfExpr) -> bool {
    let mut functions = 0;
    for outer in guard.syntax().ancestors() {
        if ast::ClosureExpr::can_cast(outer.kind())
            || ast::BlockExpr::cast(outer.clone()).is_some_and(|block| {
                block.async_token().is_some() || block.try_block_modifier().is_some()
            })
        {
            return false;
        }
        functions += usize::from(ast::Fn::can_cast(outer.kind()));
    }
    functions == 1
}

/// The one local that holds the result of the call: `let got = f(1, 5);`. A
/// name bound twice, or a `mut` one, holds other values too.
fn local_holding(body: &SyntaxNode, owner: &str, arguments: &[String]) -> Option<String> {
    let mut held = body
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|binding| {
            binding.initializer().is_some_and(|value| {
                is_call_of(&value.syntax().text().to_string(), owner, arguments)
            })
        });
    let Some(ast::Pat::IdentPat(pattern)) = held.next()?.pat() else {
        return None;
    };
    if held.next().is_some() || pattern.mut_token().is_some() || pattern.ref_token().is_some() {
        return None;
    }
    let name = pattern.name()?.text().to_string();
    let bound = body
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|other| other.name().is_some_and(|other| other.text() == name))
        .count();
    (bound == 1).then_some(name)
}

/// Whether `operand` is one call of `owner` with `arguments` and nothing else.
fn is_call_of(operand: &str, owner: &str, arguments: &[String]) -> bool {
    let Some(calls) = owner_calls(operand, owner) else {
        return false;
    };
    let [call] = calls.as_slice() else {
        return false;
    };
    let (call, passed) = (&call.text, &call.arguments);
    let before = operand
        .split_once(&format!("{owner}("))
        .map(|(before, _)| before);
    // The caller may hold the arguments as the test spells them.
    let written = call
        .strip_prefix(owner)
        .and_then(|inside| inside.strip_prefix('('))
        .and_then(|inside| inside.strip_suffix(')'))
        .map(split_arguments);
    (passed == arguments || written.as_deref() == Some(arguments))
        && before.is_some_and(|before| {
            before
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | ':' | '.'))
        })
        && operand.len() == before.map_or(0, str::len) + call.len()
}

/// Whether two expressions are one value: literals of one value, or the same
/// spelling of a variant or a constructor over such literals (`Err(Empty)`).
pub(super) fn same_value(left: &str, right: &str) -> bool {
    are_one_literal(left, right) || (left.trim() == right.trim() && is_constructed(left))
}

/// Whether two expressions are known to be different values: two literals, two
/// variants of one enum (`Kind::Small`, `Kind::Large`; `Ok(3)`, `Err("no")`),
/// or one constructor over such values.
pub(super) fn other_value(left: &str, right: &str) -> bool {
    are_two_literals(left, right) || constructed_apart(left, right) == Some(true)
}

fn constructed_apart(left: &str, right: &str) -> Option<bool> {
    let ((left_path, left_inner), (right_path, right_inner)) =
        (constructor(left)?, constructor(right)?);
    if left_path == right_path {
        return Some(other_value(&left_inner?, &right_inner?));
    }
    let of = |path: &str| match path {
        "Ok" | "Err" => Some("Result".to_string()),
        "Some" | "None" => Some("Option".to_string()),
        _ => path
            .rsplit_once("::")
            .map(|(enumeration, _)| enumeration.to_string()),
    };
    Some(of(&left_path)? == of(&right_path)?)
}

/// The path of a variant and the one value it holds, when it holds one.
fn constructor(expression: &str) -> Option<(String, Option<String>)> {
    let expression = expression.trim();
    if !is_constructed(expression) {
        return None;
    }
    let Some((path, inside)) = expression.split_once('(') else {
        return Some((expression.to_string(), None));
    };
    let operands = split_arguments(inside.strip_suffix(')')?);
    let inner = match operands.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    Some((path.trim().to_string(), inner))
}

/// Whether `values` are all shown to be one value.
pub(super) fn one_expected_value(values: &[String]) -> bool {
    values
        .split_first()
        .is_some_and(|(first, rest)| rest.iter().all(|value| same_value(first, value)))
}

fn is_constructed(expression: &str) -> bool {
    let read = || {
        let parse = parse_clean_source_file_memoized(&format!("fn f() {{ {expression} }}"))?;
        let tail = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?
            .body()?
            .tail_expr()?;
        Some(
            tail.syntax()
                .descendants()
                .filter_map(ast::Expr::cast)
                .all(|part| match part {
                    ast::Expr::Literal(_)
                    | ast::Expr::CallExpr(_)
                    | ast::Expr::ParenExpr(_)
                    | ast::Expr::TupleExpr(_) => true,
                    // `None`, `Kind::Small`; not a local, a function or a
                    // constant, which two scopes may each define.
                    ast::Expr::PathExpr(path) => path
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| {
                            let name = name.text().to_string();
                            name.starts_with(|first: char| first.is_uppercase())
                                && name.contains(|ch: char| ch.is_lowercase())
                        }),
                    _ => false,
                }),
        )
    };
    read() == Some(true)
}
