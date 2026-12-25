//! #21241: a changed factor of a product the test expects to be zero.
//!
//! `self.n * 2` to `self.n * 3` is `0` only when `self.n` is `0`, and then
//! the old product was `0` as well. An assertion that expects `0` from the
//! owner holds on both versions, whatever receiver or argument the test uses.
//! So does one that takes another exit of the owner, because the changed line
//! only produces the result.
//!
//! The new factor must be a literal other than zero: `self.n * 0` is `0` for
//! every receiver, and a named factor may be `0` itself. A function that calls
//! itself is not read: the change runs at every step, not only for the result.

use super::context::ProbeContext;
use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reveal::contains_as_whole_word;
use super::sealed_assertion::{initializer, plain_name};
use crate::analysis::extract::assertion_oracle_text;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

/// An owner whose one change is a literal factor of the product it returns.
pub(in crate::analysis) struct ChangedFactor {
    owner: String,
}

impl ChangedFactor {
    pub(in crate::analysis) fn of(context: &ProbeContext<'_>) -> Option<Self> {
        let (old, owner) = context.owner_sole_change.as_deref().zip(context.owner_fn)?;
        let at = context.probe.location.line.checked_sub(owner.start_line)?;
        let name = owner.name.trim_start_matches("r#").to_string();
        (changes_a_returned_factor(&owner.body, at, old) && !calls_itself(&owner.body))
            .then_some(Self { owner: name })
    }

    /// Whether `assertion` expects zero from one call of the owner.
    pub(in crate::analysis) fn expects_zero(&self, test: &TestSummary, assertion: &str) -> bool {
        zero_is_expected(&test.body, assertion, &self.owner).unwrap_or(false)
    }
}

/// Whether line `at` of `body` holds a product the function returns, and `old`
/// is that line with another literal for one of its factors.
fn changes_a_returned_factor(body: &str, at: usize, old: &str) -> bool {
    let read = || {
        let new = body.lines().nth(at)?;
        let (before, after) = (product(old)?, product(new)?);
        if before.len() != after.len() {
            return None;
        }
        let mut moved = before.iter().zip(&after).filter(|(old, new)| old != new);
        let ((old, new), None) = (moved.next()?, moved.next()) else {
            return None;
        };
        let new = number(new)?;
        (number(old).is_some() && new != 0.0 && is_returned(body, at)?).then_some(())
    };
    read().is_some()
}

/// Whether the function in `body` holds a call of its own name.
fn calls_itself(body: &str) -> bool {
    let read = || {
        let parse = parse_clean_source_file_memoized(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let own = function.name()?;
        let is_own = |name: ast::NameRef| {
            name.text().trim_start_matches("r#") == own.text().trim_start_matches("r#")
        };
        Some(function.syntax().descendants().any(|node| {
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                return call.name_ref().is_some_and(is_own);
            }
            ast::CallExpr::cast(node)
                .and_then(|call| match call.expr()? {
                    ast::Expr::PathExpr(callee) => callee.path()?.segment()?.name_ref(),
                    _ => None,
                })
                .is_some_and(is_own)
        }))
    };
    read().unwrap_or(true)
}

/// The factors of a line that is one product: `return a * 2;` is `a`, `2`.
fn product(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let line = line.strip_prefix("return ").unwrap_or(line);
    let value = parse_expression(line.strip_suffix(';').unwrap_or(line))?;
    let mut factors = Vec::new();
    collect_factors(&value, &mut factors)?;
    (factors.len() > 1).then_some(factors)
}

fn collect_factors(value: &ast::Expr, factors: &mut Vec<String>) -> Option<()> {
    match value {
        ast::Expr::BinExpr(pair)
            if pair.op_kind() == Some(ast::BinaryOp::ArithOp(ast::ArithOp::Mul)) =>
        {
            collect_factors(&pair.lhs()?, factors)?;
            collect_factors(&pair.rhs()?, factors)?;
        }
        ast::Expr::ParenExpr(inner) => match inner.expr()? {
            product @ ast::Expr::BinExpr(_) if is_product(&product) => {
                collect_factors(&product, factors)?;
            }
            _ => factors.push(value.syntax().text().to_string()),
        },
        _ => factors.push(value.syntax().text().to_string()),
    }
    Some(())
}

fn is_product(value: &ast::Expr) -> bool {
    matches!(value, ast::Expr::BinExpr(pair)
        if pair.op_kind() == Some(ast::BinaryOp::ArithOp(ast::ArithOp::Mul)))
}

/// The value of a decimal literal with or without a type suffix.
fn number(text: &str) -> Option<f64> {
    let ast::Expr::Literal(literal) = parse_expression(text)? else {
        return None;
    };
    match literal.kind() {
        ast::LiteralKind::IntNumber(number) => number.value().ok().map(|value| value as f64),
        ast::LiteralKind::FloatNumber(_) => {
            let text = text.trim().replace('_', "");
            let text = text.strip_suffix("f32").unwrap_or(&text);
            text.strip_suffix("f64").unwrap_or(text).parse().ok()
        }
        _ => None,
    }
}

/// Whether the expression on line `at` is what the function returns: the
/// operand of a `return`, or the tail of the body or of a branch of it.
fn is_returned(body: &str, at: usize) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let start: usize = body.split_inclusive('\n').take(at).map(str::len).sum();
    let line = body.get(start..)?.lines().next()?;
    let written = start + (line.len() - line.trim_start().len());
    let end = start + line.trim_end().len();
    let node = function
        .syntax()
        .descendants()
        .filter(|node| {
            let range = node.text_range();
            usize::from(range.start()) == written
                && (usize::from(range.end()) == end || usize::from(range.end()) + 1 == end)
        })
        .find(|node| {
            ast::ReturnExpr::can_cast(node.kind())
                || ast::Expr::cast(node.clone()).is_some_and(|value| is_product(&value))
        })?;
    if ast::ReturnExpr::can_cast(node.kind()) {
        return Some(
            !node
                .ancestors()
                .take_while(|above| above != function.syntax())
                .any(|above| {
                    ast::ClosureExpr::can_cast(above.kind())
                        || ast::BlockExpr::cast(above)
                            .is_some_and(|block| block.modifier().is_some())
                }),
        );
    }
    let mut child = node;
    loop {
        let parent = child.parent()?;
        if &parent == function.syntax() {
            return Some(true);
        }
        let passes = if let Some(list) = ast::StmtList::cast(parent.clone()) {
            list.tail_expr().is_some_and(|tail| tail.syntax() == &child)
        } else if let Some(block) = ast::BlockExpr::cast(parent.clone()) {
            block.modifier().is_none()
        } else if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
            branch
                .condition()
                .is_some_and(|condition| condition.syntax() != &child)
        } else if let Some(arm) = ast::MatchArm::cast(parent.clone()) {
            arm.expr().is_some_and(|value| value.syntax() == &child)
        } else {
            ast::MatchArmList::can_cast(parent.kind())
                || (ast::MatchExpr::can_cast(parent.kind())
                    && ast::MatchArmList::can_cast(child.kind()))
        };
        if !passes {
            return Some(false);
        }
        child = parent;
    }
}

fn zero_is_expected(body: &str, assertion: &str, owner: &str) -> Option<bool> {
    let ast::Expr::MacroExpr(call) = parse_expression(assertion_oracle_text(assertion)?.trim())?
    else {
        return None;
    };
    let call = call.macro_call()?;
    let operands = macro_arguments(&call)?;
    let (left, right) = match call.path()?.segment()?.name_ref()?.text().trim() {
        "assert_eq" => {
            let [left, right, ..] = operands.as_slice() else {
                return None;
            };
            (parse_expression(left)?, parse_expression(right)?)
        }
        "assert" => {
            let ast::Expr::BinExpr(pair) = parse_expression(operands.first()?)? else {
                return None;
            };
            let equality = ast::CmpOp::Eq { negated: false };
            if pair.op_kind() != Some(ast::BinaryOp::CmpOp(equality)) {
                return None;
            }
            (pair.lhs()?, pair.rhs()?)
        }
        _ => return None,
    };
    let zero = |value: &ast::Expr| number(&value.syntax().text().to_string()) == Some(0.0);
    let value = match (zero(&left), zero(&right)) {
        (true, false) => right,
        (false, true) => left,
        _ => return None,
    };
    let parse = parse_clean_source_file_memoized(body)?;
    let body = parse.tree().syntax().clone();
    let bound = match &value {
        ast::Expr::PathExpr(path) => {
            let name = plain_name(path)?;
            Some((initializer(&body, &name)?, name))
        }
        _ => None,
    };
    let (value, local) = match bound {
        Some((value, name)) => (value, Some(name)),
        None => (value, None),
    };
    Some(is_owner_call(&value, owner)? && !feeds_the_call(&body, owner, local.as_deref()))
}

/// Whether `value` is one call of the owner whose receiver and arguments do
/// not come from the owner.
fn is_owner_call(value: &ast::Expr, owner: &str) -> Option<bool> {
    let (name, inputs) = match value {
        ast::Expr::MethodCallExpr(call) => {
            let mut inputs = vec![call.receiver()?.syntax().text().to_string()];
            inputs.push(call.arg_list()?.syntax().text().to_string());
            (call.name_ref()?, inputs)
        }
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            (
                callee.path()?.segment()?.name_ref()?,
                vec![call.arg_list()?.syntax().text().to_string()],
            )
        }
        _ => return None,
    };
    Some(
        name.text().trim_start_matches("r#") == owner
            && !inputs
                .iter()
                .any(|input| contains_as_whole_word(input, owner)),
    )
}

/// Whether another local or an assignment takes a value of the owner, which
/// may reach the asserted call as an input.
fn feeds_the_call(body: &SyntaxNode, owner: &str, asserted: Option<&str>) -> bool {
    let mentions = |node: &SyntaxNode| contains_as_whole_word(&node.text().to_string(), owner);
    body.descendants().any(|node| {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            let bound = match statement.pat() {
                Some(ast::Pat::IdentPat(pattern)) => pattern.name(),
                _ => None,
            };
            let own = bound.is_some_and(|bound| Some(bound.text()) == asserted);
            return !own && mentions(&node);
        }
        ast::BinExpr::cast(node.clone())
            .is_some_and(|pair| matches!(pair.op_kind(), Some(ast::BinaryOp::Assignment { .. })))
            && mentions(&node)
    })
}

#[cfg(test)]
mod tests;
