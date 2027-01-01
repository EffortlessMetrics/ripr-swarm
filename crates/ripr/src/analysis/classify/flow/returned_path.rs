//! #21796: an enum variant written as a path on a line of its own is a
//! returned value, as a literal there is. rustfmt gives an `if`/`else` over
//! variants that layout as soon as it outgrows one line, so the one-line
//! reading of [`super::tail_if_branch_value`] never sees it.
//!
//! Only the return sink is given here. Whether a test pins the arm stays with
//! the readers that hold a literal arm to it.

use super::{
    LocalTextFact, branch_is_diverging, is_plain_identifier, is_quoted_literal,
    looks_like_branch_tail_expression,
};
use crate::analysis::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::Probe;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasName},
};

/// The variant the changed condition returns when it holds: the then-arm of
/// an `if` (or an `else if`) in returned position whose condition the probe
/// is. Fails closed unless every arm from there on is one plain value and
/// none of them can be the variant under another spelling (#9843).
pub(super) fn condition_selects_variant(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    let owner = owned(probe, owner)?;
    let expression = code(&probe.expression);
    let mut selected = None;
    for returned in returned_expressions(owner)? {
        let ast::Expr::IfExpr(conditional) = returned else {
            continue;
        };
        let condition = conditional.condition()?;
        if line_of(owner, condition.syntax()) != Some(probe.location.line)
            || code(&condition.syntax().text().to_string()) != expression
        {
            continue;
        }
        if selected.replace(conditional).is_some() {
            return None;
        }
    }
    let selected = selected?;
    let first = only_value(selected.then_branch()?)?;
    // A one-line `if` has its own reading.
    let line = line_of(owner, first.syntax()).filter(|line| *line != probe.location.line)?;
    let first = first.syntax().text().to_string();
    let variant = variant_name(&first)?;
    let mut arms = Vec::new();
    else_values(&selected, &mut arms)?;
    let decides = arms.iter().all(|arm| {
        let arm = arm.syntax().text().to_string();
        branch_is_diverging(&arm)
            || variant_name(&arm).map_or_else(
                // A constant or a binding may hold the variant itself.
                || {
                    !arm.contains('\n')
                        && !arm.split("::").all(is_plain_identifier)
                        && (looks_like_branch_tail_expression(&arm) || is_quoted_literal(&arm))
                },
                |other| other != variant,
            )
    });
    let mut answers: Vec<String> = arms
        .iter()
        .map(|arm| arm.syntax().text().to_string())
        .collect();
    answers.push(first.clone());
    (decides && !earlier_exit_may_answer(&selected, &answers))
        .then_some(LocalTextFact { line, text: first })
}

/// Whether a `return` before the `if` may give one of its `answers`: the test
/// then learns nothing about the condition. A guard that is a statement of
/// the owner's body itself is followed by the readers of the pin, so only a
/// deeper one (in a loop, a `match`, an `if let`) counts here.
fn earlier_exit_may_answer(selected: &ast::IfExpr, answers: &[String]) -> bool {
    let Some(function) = selected.syntax().ancestors().find_map(ast::Fn::cast) else {
        return true;
    };
    let body = function
        .body()
        .and_then(|body| body.stmt_list())
        .map(|list| list.syntax().clone());
    function
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
        .filter(|returned| {
            !selected
                .syntax()
                .text_range()
                .contains_range(returned.syntax().text_range())
                && returned
                    .syntax()
                    .ancestors()
                    .find_map(|node| {
                        ast::ClosureExpr::can_cast(node.kind())
                            .then_some(false)
                            .or_else(|| ast::Fn::can_cast(node.kind()).then_some(true))
                    })
                    .unwrap_or(false)
        })
        .filter(|returned| !is_top_level_guard(returned, body.as_ref()))
        .any(|returned| {
            let Some(value) = returned.expr() else {
                return true;
            };
            let value = value.syntax().text().to_string();
            variant_name(&value).is_none_or(|early| {
                answers
                    .iter()
                    .any(|answer| variant_name(answer).is_none_or(|variant| variant == early))
            })
        })
}

/// Whether `returned` ends the block of a plain `if` that is a statement of
/// the owner's `body`.
fn is_top_level_guard(returned: &ast::ReturnExpr, body: Option<&SyntaxNode>) -> bool {
    let Some(guard) = returned.syntax().ancestors().find_map(ast::IfExpr::cast) else {
        return false;
    };
    let plain = guard.condition().is_some_and(|condition| {
        !condition
            .syntax()
            .descendants_with_tokens()
            .any(|part| part.as_token().is_some_and(|token| token.text() == "let"))
    });
    plain
        && guard
            .syntax()
            .parent()
            .and_then(ast::ExprStmt::cast)
            .and_then(|statement| statement.syntax().parent())
            .as_ref()
            == body
}

/// The changed line when it is one `Enum::Variant` the owner returns: its
/// tail, or an arm of an `if` there. The caller asks whether a `cfg` twin of
/// the owner may run instead, as for a bare returned name (#13037).
pub(super) fn changed_variant_returned(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    let owner = owned(probe, owner)?;
    let text = code(&probe.expression);
    variant_name(&text)?;
    if probe.after.as_deref().map(code).as_deref() != Some(text.as_str()) {
        return None;
    }
    let mut found = returned_expressions(owner)?.into_iter().filter(|returned| {
        line_of(owner, returned.syntax()) == Some(probe.location.line)
            && returned.syntax().text() == text.as_str()
    });
    let line = line_of(owner, found.next()?.syntax())?;
    found
        .next()
        .is_none()
        .then_some(LocalTextFact { line, text })
}

/// `Enum::Variant` in a path of plain names: the last segment. Two spellings
/// of one variant (`Tier::Gold`, `Self::Gold`, `crate::Tier::Gold`) share it.
/// A constant (`Tier::DEFAULT`) is not a variant: which value it holds is not
/// read here.
fn variant_name(path: &str) -> Option<&str> {
    let (qualifier, name) = path.rsplit_once("::")?;
    let camel_case = name.starts_with(|first: char| first.is_ascii_uppercase())
        && (name.len() == 1 || name.contains(|each: char| each.is_ascii_lowercase()));
    (camel_case && is_plain_identifier(name) && qualifier.split("::").all(is_plain_identifier))
        .then_some(name)
}

fn owned<'a>(probe: &Probe, owner: Option<&'a FunctionSummary>) -> Option<&'a FunctionSummary> {
    owner.filter(|owner| {
        probe.owner.as_ref() == Some(&owner.id) && probe.location.file.ends_with(&owner.file)
    })
}

fn code(text: &str) -> String {
    text.trim().trim_end_matches(',').trim().to_string()
}

fn line_of(owner: &FunctionSummary, node: &SyntaxNode) -> Option<usize> {
    let before = owner.body.get(..usize::from(node.text_range().start()))?;
    Some(owner.start_line + before.bytes().filter(|byte| *byte == b'\n').count())
}

/// Every expression whose value the owner returns by falling off its end: the
/// tail and, for an `if` there, the `if` itself and the tail of each branch.
/// `None` for an owner that returns nothing or does not parse alone.
fn returned_expressions(owner: &FunctionSummary) -> Option<Vec<ast::Expr>> {
    let parse = parse_clean_source_file(&owner.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    if items.next().is_some()
        || function.name()?.text() != owner.name
        || function.ret_type()?.ty()?.syntax().text() == "()"
    {
        return None;
    }
    let mut pending = vec![function.body()?.tail_expr()?];
    let mut returned = Vec::new();
    while let Some(expression) = pending.pop() {
        match &expression {
            ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
                pending.extend(block.tail_expr());
            }
            ast::Expr::IfExpr(conditional) => {
                pending.extend(conditional.then_branch().and_then(|then| then.tail_expr()));
                pending.extend(match conditional.else_branch() {
                    Some(ast::ElseBranch::Block(block)) => Some(ast::Expr::BlockExpr(block)),
                    Some(ast::ElseBranch::IfExpr(next)) => Some(ast::Expr::IfExpr(next)),
                    None => None,
                });
            }
            _ => {}
        }
        returned.push(expression);
    }
    Some(returned)
}

/// The value of a block that holds nothing else.
fn only_value(block: ast::BlockExpr) -> Option<ast::Expr> {
    let list = block.stmt_list()?;
    (block.modifier().is_none() && list.statements().next().is_none())
        .then(|| list.tail_expr())
        .flatten()
}

/// The values of every arm after the first one of an `if` chain. `None` when
/// an arm does more than give a value, or the chain has no final `else`.
fn else_values(conditional: &ast::IfExpr, arms: &mut Vec<ast::Expr>) -> Option<()> {
    let mut next = conditional.else_branch()?;
    loop {
        match next {
            ast::ElseBranch::Block(block) => {
                arms.push(only_value(block)?);
                return Some(());
            }
            ast::ElseBranch::IfExpr(chained) => {
                arms.push(only_value(chained.then_branch()?)?);
                next = chained.else_branch()?;
            }
        }
    }
}

#[cfg(test)]
mod tests;
