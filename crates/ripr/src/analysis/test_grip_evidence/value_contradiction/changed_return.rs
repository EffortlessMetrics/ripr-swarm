//! #20528: read a changed return expression apart from the exits around it.
//!
//! The both-versions fold evaluates a whole owner body and stops at a guard
//! such as `if n > 100 { return None; }`. An exact pin at an input where the
//! changed payload and its baseline agree (`Some(n * 2)` to `Some(n * 3)` at
//! `n = 0`) then kept its `exposed` reading beside any second exit.
//!
//! When the two versions differ in exactly one returned expression, the rest
//! of the body does the same thing in both. At a given input the owner either
//! returns that expression, or takes the same other path in both versions.
//! Equal values of the expression at an input therefore mean equal results of
//! the owner there, whichever exit the call takes, so no guard needs to be
//! evaluated. The converse does not hold: a differing expression may sit
//! behind an exit the call never reaches. The reading only withholds credit.
//!
//! A test that also pins the other exit (`bump(200)` is `None`) calls the
//! owner where the expressions differ but are not reached. The second reading
//! keeps the `if` conditions the fold can evaluate on the way to the
//! expression, and gives both versions one placeholder where they fail.
//!
//! Known limit: guards that leave only inputs at which the versions agree
//! make the change an equivalent rewrite, which this reading does not detect.

use super::owner_fold::OwnerFold;
use super::{
    InvisibilityReason, ReceiverReadings, assertion_operands, code_name_tokens, count_name_tokens,
    relational_assertion,
};
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::{parse_clean_source_file, parse_clean_source_file_memoized};
use crate::analysis::test_grip_evidence::change_is_invisible_at_receiver;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange,
    ast::{self, HasArgList, HasName},
};

/// The owner reduced to its one changed return expression, with that
/// expression's text in the baseline and in the current version.
pub(super) struct ChangedReturn {
    pub(super) owner: FunctionSummary,
    pub(super) before: String,
    pub(super) after: String,
}

/// [`change_is_invisible_at_receiver`], then the same reading of the one
/// changed return expression: a second exit (`if n > 100 { return None; }`)
/// stops the whole-body fold.
pub(in crate::analysis) fn change_is_invisible_at_receiver_or_changed_return(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    receiver: ReceiverReadings<'_>,
    integer_names_trusted: bool,
    index: Option<&RustIndex>,
) -> Option<InvisibilityReason> {
    change_is_invisible_at_receiver(
        owner,
        before,
        after,
        tests,
        receiver,
        integer_names_trusted,
        index,
    )
    .or_else(|| {
        changed_return_readings(owner, before, after, tests)
            .iter()
            .find_map(|changed| {
                change_is_invisible_at_receiver(
                    &changed.owner,
                    &changed.before,
                    &changed.after,
                    tests,
                    receiver,
                    integer_names_trusted,
                    index,
                )
            })
    })
}

/// `owner` rebuilt as its own signature around the one returned expression
/// `before` to `after` changes: the expression alone, then the expression
/// under the conditions that lead to it. Empty when the change is anywhere
/// else, or when the expression may read something the signature does not
/// supply. Either reading that finds the versions equal settles the matter.
pub(super) fn changed_return_readings(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> Vec<ChangedReturn> {
    read_changed_return(owner, before, after, tests).unwrap_or_default()
}

fn read_changed_return(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> Option<Vec<ChangedReturn>> {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return None;
    }
    // A recursive owner may return the changed expression at another input
    // from an exit both versions spell alike.
    if code_name_tokens(current, &owner.name) != 1 {
        return None;
    }
    if !tests
        .iter()
        .all(|test| reads_one_call_by_value(test, &owner.name))
    {
        return None;
    }
    let baseline = current.replacen(after, before, 1);
    let function = function_of(parse_clean_source_file_memoized(current)?.tree())?;
    let baseline_function = function_of(parse_clean_source_file(&baseline)?.tree())?;
    let returned = returned_expressions(&function)?;
    let baseline_returned = returned_expressions(&baseline_function)?;
    if returned.len() != baseline_returned.len() {
        return None;
    }
    let mut changed = returned
        .iter()
        .zip(&baseline_returned)
        .filter(|(current, baseline)| current.syntax().text() != baseline.syntax().text());
    let (Some((expression, baseline_expression)), None) = (changed.next(), changed.next()) else {
        return None;
    };
    let surroundings = around(current, expression.syntax().text_range())?;
    if surroundings != around(&baseline, baseline_expression.syntax().text_range())? {
        return None;
    }
    if !inputs_are_untouched(
        &function,
        &[expression.syntax(), baseline_expression.syntax()],
    ) {
        return None;
    }
    let block_start = usize::from(function.body()?.syntax().text_range().start());
    let signature = current.get(..block_start)?;
    let rebuilt = |before: String, after: String| {
        let mut owner = owner.clone();
        owner.body = format!("{signature}{{{after}}}\n").into();
        ChangedReturn {
            owner,
            before,
            after,
        }
    };
    // The surrounding line breaks keep a short expression (`n`) distinct from
    // the same name in the signature.
    let alone = |expression: &ast::Expr| format!("\n    {}\n", expression.syntax().text());
    let mut readings = vec![rebuilt(alone(baseline_expression), alone(expression))];
    let conditions: Vec<PathCondition> = path_conditions(expression, &function)
        .into_iter()
        .filter(|condition| condition.is_readable(&function, current))
        .collect();
    if !conditions.is_empty() {
        let under = |expression: &ast::Expr| {
            format!("\n    {}\n", under_conditions(expression, &conditions))
        };
        readings.push(rebuilt(under(baseline_expression), under(expression)));
    }
    Some(readings)
}

/// An `if` condition and the value it must have for the call to go on to the
/// changed expression.
struct PathCondition {
    condition: ast::Expr,
    holds: bool,
}

impl PathCondition {
    /// Whether the fold evaluates the condition from the owner's inputs. One
    /// it does not read is left out: the expressions then have to agree at
    /// that call, reached or not.
    fn is_readable(&self, function: &ast::Fn, owner_text: &str) -> bool {
        if !inputs_are_untouched(function, &[self.condition.syntax()]) {
            return false;
        }
        let Some(signature) = function
            .param_list()
            .and_then(|params| owner_text.get(..usize::from(params.syntax().text_range().end())))
        else {
            return false;
        };
        let text = format!("{signature} -> bool {{ {} }}\n", self.condition.syntax());
        OwnerFold::read(&text).is_some_and(|fold| {
            let receiver = fold.has_receiver().then(|| {
                fold.receiver_fields()
                    .iter()
                    .map(|field| (field.clone(), 1))
                    .collect()
            });
            fold.at(receiver.as_ref(), &vec![1; fold.flat_parameters()])
                .is_some()
        })
    }
}

/// The conditions every call that returns `expression` has met: each
/// enclosing `if` on the branch taken, and each earlier `if` beside it that
/// returns and was therefore not taken.
fn path_conditions(expression: &ast::Expr, function: &ast::Fn) -> Vec<PathCondition> {
    let mut conditions = Vec::new();
    let mut inner = expression.syntax().clone();
    for node in expression
        .syntax()
        .ancestors()
        .skip(1)
        .take_while(|node| node != function.syntax())
    {
        if let Some(branches) = ast::IfExpr::cast(node.clone()) {
            let in_then = branches
                .then_branch()
                .is_some_and(|then| *then.syntax() == inner);
            let in_condition = branches
                .condition()
                .is_some_and(|condition| *condition.syntax() == inner);
            if let Some(condition) = branches.condition().filter(|_| !in_condition) {
                conditions.push(PathCondition {
                    condition,
                    holds: in_then,
                });
            }
        }
        if let Some(list) = ast::StmtList::cast(node.clone()) {
            for statement in list.statements().take_while(|statement| {
                statement.syntax().text_range().end() <= inner.text_range().start()
            }) {
                let ast::Stmt::ExprStmt(statement) = statement else {
                    continue;
                };
                let Some(ast::Expr::IfExpr(guard)) = statement.expr() else {
                    continue;
                };
                if guard.else_branch().is_none()
                    && guard
                        .then_branch()
                        .is_some_and(|then| ends_in_return(&then))
                    && let Some(condition) = guard.condition()
                {
                    conditions.push(PathCondition {
                        condition,
                        holds: false,
                    });
                }
            }
        }
        inner = node;
    }
    conditions
}

/// Whether the block's last expression is a `return`, so control never goes
/// on past it.
fn ends_in_return(block: &ast::BlockExpr) -> bool {
    let Some(list) = block.stmt_list() else {
        return false;
    };
    let last = list.tail_expr().or_else(|| match list.statements().last() {
        Some(ast::Stmt::ExprStmt(statement)) => statement.expr(),
        _ => None,
    });
    matches!(last, Some(ast::Expr::ReturnExpr(_)))
}

/// `expression` where every condition holds as required, and `0` in both
/// versions where one does not. A `Some(..)`, `Ok(..)` or `Err(..)` stays
/// outside, where the fold peels it.
fn under_conditions(expression: &ast::Expr, conditions: &[PathCondition]) -> String {
    let payload = match expression {
        ast::Expr::CallExpr(call) => call
            .expr()
            .map(|callee| callee.syntax().text().to_string())
            .filter(|callee| matches!(callee.as_str(), "Some" | "Ok" | "Err"))
            .zip(call.arg_list().and_then(|list| {
                let mut arguments = list.args();
                arguments.next().filter(|_| arguments.next().is_none())
            })),
        _ => None,
    };
    let (constructor, value) = match &payload {
        Some((constructor, value)) => (Some(constructor), value),
        None => (None, expression),
    };
    let guarded = conditions
        .iter()
        .fold(value.syntax().text().to_string(), |inner, condition| {
            let test = condition.condition.syntax();
            if condition.holds {
                format!("if {test} {{ {inner} }} else {{ 0 }}")
            } else {
                format!("if {test} {{ 0 }} else {{ {inner} }}")
            }
        });
    match constructor {
        Some(constructor) => format!("{constructor}({guarded})"),
        None => guarded,
    }
}

/// Whether every assertion of `test` that names the owner compares the value
/// of one call. A comparison between two calls, or a call fed by another,
/// relates inputs that may leave through different exits, and there equal
/// return expressions do not settle the outcome.
fn reads_one_call_by_value(test: &TestSummary, owner_name: &str) -> bool {
    test.assertions.iter().all(|oracle| {
        relational_assertion(&oracle.text, owner_name).is_none()
            && assertion_operands(&oracle.text, test.body.as_str())
                .iter()
                .all(|operand| count_name_tokens(&operand.text, owner_name) <= 1)
    })
}

fn function_of(file: ast::SourceFile) -> Option<ast::Fn> {
    file.syntax().descendants().find_map(ast::Fn::cast)
}

fn around(text: &str, range: TextRange) -> Option<(&str, &str)> {
    Some((
        text.get(..usize::from(range.start()))?,
        text.get(usize::from(range.end())..)?,
    ))
}

/// Each expression whose value the function returns, in source order: the
/// tail and every `return` operand, followed into `if` branches, `match` arms
/// and plain blocks. `None` when the body declares an item, which may give a
/// name in the expression another meaning.
fn returned_expressions(function: &ast::Fn) -> Option<Vec<ast::Expr>> {
    let body = function.body()?;
    if body
        .syntax()
        .descendants()
        .any(|node| ast::Item::can_cast(node.kind()))
    {
        return None;
    }
    let mut returned = Vec::new();
    push_returned(ast::Expr::BlockExpr(body.clone()), &mut returned);
    for exit in body
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
    {
        if leaves_the_function(exit.syntax(), &body)
            && let Some(value) = exit.expr()
        {
            push_returned(value, &mut returned);
        }
    }
    returned.sort_by_key(|expression| expression.syntax().text_range().start());
    Some(returned)
}

/// Whether a `return` inside `body` returns from the function itself, not
/// from a closure or an `async` block.
fn leaves_the_function(exit: &SyntaxNode, body: &ast::BlockExpr) -> bool {
    exit.ancestors()
        .take_while(|node| node != body.syntax())
        .all(|node| {
            !ast::ClosureExpr::can_cast(node.kind())
                && ast::BlockExpr::cast(node).is_none_or(|block| block.modifier().is_none())
        })
}

fn push_returned(expression: ast::Expr, returned: &mut Vec<ast::Expr>) {
    match &expression {
        ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
            if let Some(tail) = block.stmt_list().and_then(|list| list.tail_expr()) {
                push_returned(tail, returned);
            }
        }
        ast::Expr::IfExpr(branches) if branches.else_branch().is_some() => {
            if let Some(then) = branches.then_branch() {
                push_returned(ast::Expr::BlockExpr(then), returned);
            }
            match branches.else_branch() {
                Some(ast::ElseBranch::Block(block)) => {
                    push_returned(ast::Expr::BlockExpr(block), returned);
                }
                Some(ast::ElseBranch::IfExpr(nested)) => {
                    push_returned(ast::Expr::IfExpr(nested), returned);
                }
                None => {}
            }
        }
        ast::Expr::MatchExpr(matched) => {
            for arm in matched
                .match_arm_list()
                .into_iter()
                .flat_map(|arms| arms.arms())
            {
                if let Some(value) = arm.expr() {
                    push_returned(value, returned);
                }
            }
        }
        // `return Some(n);` as the tail is found as a `return` operand.
        ast::Expr::ReturnExpr(_) => {}
        _ => returned.push(expression),
    }
}

/// Whether every name `expressions` read still means what the signature
/// binds, and holds the caller's value, wherever the body evaluates them: no
/// `mut` parameter or `&mut` type, no pattern in the body binding a name they
/// spell, and no statement macro given one (`shadow!(n);` may rebind it).
fn inputs_are_untouched(function: &ast::Fn, expressions: &[&SyntaxNode]) -> bool {
    let (Some(params), Some(body)) = (function.param_list(), function.body()) else {
        return false;
    };
    if params
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == ra_ap_syntax::SyntaxKind::MUT_KW)
    {
        return false;
    }
    let names = |node: &SyntaxNode| -> std::collections::BTreeSet<String> {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
            .map(|token| token.text().trim_start_matches("r#").to_string())
            .collect()
    };
    let read: std::collections::BTreeSet<String> = expressions
        .iter()
        .flat_map(|expression| names(expression))
        .collect();
    let rebinds = body
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| pattern.name())
        .any(|name| read.contains(name.text().trim_start_matches("r#")));
    let macro_may_rebind = body
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| !names(call.syntax()).is_disjoint(&read));
    !rebinds && !macro_may_rebind
}
