//! Whether every related test runs a changed arithmetic operator with the
//! right operand at which the old and the new operator agree (#20711,
//! RIPR-SPEC-0197): `x * 1 == x / 1` and `x + 0 == x - 0`. The same-value
//! fold reads this for plain integers; a float cast, a `T::from(..)` or a
//! `const`-like method on the operand puts it out of that fold's reach.
//! Withhold only: every unread shape is `false` and keeps today's reading.

use super::zero_factor::{INTEGER_TYPES, owner_calls};
use super::{body_declares_same_name_fn, code_name_tokens};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasArgList, ast::HasGenericArgs, ast::HasName};

/// The operand at which the two operators of a changed pair agree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Neutral {
    /// `+` and `-` agree at a right operand of zero.
    Zero,
    /// `*` and `/` agree at a right operand of one.
    One,
}

impl Neutral {
    fn of(old: ast::ArithOp, new: ast::ArithOp) -> Option<Self> {
        use ast::ArithOp::{Add, Div, Mul, Sub};
        match (old, new) {
            (Mul, Div) | (Div, Mul) => Some(Self::One),
            (Add, Sub) | (Sub, Add) => Some(Self::Zero),
            _ => None,
        }
    }

    /// Whether `text` is a decimal integer or float literal of this value,
    /// with an optional type suffix.
    fn is_written_as(self, text: &str) -> bool {
        let text = text.trim();
        let digits = NUMERIC_SUFFIXES
            .iter()
            .chain(INTEGER_TYPES.iter())
            .find_map(|suffix| text.strip_suffix(suffix))
            .unwrap_or(text);
        if !digits.starts_with(|ch: char| ch.is_ascii_digit())
            || !digits
                .chars()
                .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '_'))
        {
            return false;
        }
        let digits = digits.replace('_', "");
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits.as_str(), ""));
        let whole = whole.trim_start_matches('0');
        fraction.chars().all(|ch| ch == '0')
            && match self {
                Self::Zero => whole.is_empty(),
                Self::One => whole == "1",
            }
    }
}

const NUMERIC_SUFFIXES: [&str; 2] = ["f32", "f64"];

/// A parameter of the owner that the right operand reads, and how.
struct OperandSource {
    parameter: String,
    /// The no-argument method called on the parameter (`unit.bytes()`).
    method: Option<String>,
}

/// One parameter that keeps its argument's value for the whole body.
struct Parameter {
    name: String,
    ty: String,
    position: usize,
}

struct Parameters {
    arity: usize,
    plain: Vec<Parameter>,
}

/// True when `before` and `after` are one binary operation that differs only
/// in its operator, the operators agree at a neutral right operand, at least
/// one related test names `owner`, and every mention of `owner` in every such
/// test is a call that makes the right operand neutral.
///
/// Both operands must read as primitive numbers from their own text, because
/// a user type may give `*` and `/` any meaning.
pub(in crate::analysis) fn every_call_leaves_the_right_operand_neutral(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
    index: &RustIndex,
) -> bool {
    if owner.body.matches(after.trim()).count() != 1
        || !matches!(
            owner.item.container,
            FunctionContainer::Free | FunctionContainer::Inherent { .. }
        )
    {
        return false;
    }
    let (Some(old), Some(new)) = (tail_operation(before), tail_operation(after)) else {
        return false;
    };
    let same_text =
        |left: &ast::Expr, right: &ast::Expr| left.syntax().text() == right.syntax().text();
    if !same_text(&old.left, &new.left) || !same_text(&old.right, &new.right) {
        return false;
    }
    let Some(neutral) = Neutral::of(old.operator, new.operator) else {
        return false;
    };
    let Some(parameters) = plain_parameters(owner.body.as_str()) else {
        return false;
    };
    if !is_primitive_number(&new.left, &parameters) {
        return false;
    }
    let Some(source) = operand_source(&new.right) else {
        return false;
    };
    let Some(parameter) = parameters
        .plain
        .iter()
        .find(|parameter| parameter.name == source.parameter)
    else {
        return false;
    };
    let neutral_argument = |argument: &str| match source.method.as_deref() {
        None => is_numeric_type(&parameter.ty) && neutral.is_written_as(argument),
        Some(method) => variant_method_is_neutral(index, &parameter.ty, method, argument, neutral),
    };

    let mut named = false;
    for test in tests {
        if code_name_tokens(test.body.as_str(), &owner.name) == 0 {
            continue;
        }
        named = true;
        if test
            .let_bindings
            .iter()
            .any(|binding| binding.name == owner.name)
            || body_declares_same_name_fn(test, &owner.name)
        {
            return false;
        }
        let Some(calls) = owner_calls(test.body.as_str(), &owner.name, owner.item.has_self_param)
        else {
            return false;
        };
        if !calls.iter().all(|arguments| {
            arguments.len() == parameters.arity
                && arguments
                    .get(parameter.position)
                    .is_some_and(|argument| neutral_argument(argument))
        }) {
            return false;
        }
    }
    named
}

struct Operation {
    left: ast::Expr,
    operator: ast::ArithOp,
    right: ast::Expr,
}

/// The one arithmetic operation `text` is.
fn tail_operation(text: &str) -> Option<Operation> {
    let wrapped = format!("fn changed() {{ {} }}", text.trim());
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let ast::Expr::BinExpr(operation) = body.tail_expr()? else {
        return None;
    };
    let ast::BinaryOp::ArithOp(operator) = operation.op_kind()? else {
        return None;
    };
    Some(Operation {
        left: operation.lhs()?,
        operator,
        right: operation.rhs()?,
    })
}

fn is_numeric_type(ty: &str) -> bool {
    let ty = ty.trim();
    INTEGER_TYPES.contains(&ty) || NUMERIC_SUFFIXES.contains(&ty)
}

/// `expr` without the parentheses, numeric casts and `T::from(..)` calls
/// around it. None of them turns a zero or a one into another value.
/// The flag says whether one of them fixed the result to a primitive number.
fn without_conversions(expr: &ast::Expr) -> Option<(ast::Expr, bool)> {
    let mut expr = expr.clone();
    let mut converted = false;
    loop {
        expr = match &expr {
            ast::Expr::ParenExpr(paren) => paren.expr()?,
            ast::Expr::CastExpr(cast) => {
                if !is_numeric_type(&cast.ty()?.syntax().text().to_string()) {
                    return None;
                }
                converted = true;
                cast.expr()?
            }
            ast::Expr::CallExpr(call) => {
                let callee = call.expr()?.syntax().text().to_string();
                if !callee.strip_suffix("::from").is_some_and(is_numeric_type) {
                    return Some((expr, converted));
                }
                let mut arguments = call.arg_list()?.args();
                let (argument, None) = (arguments.next()?, arguments.next()) else {
                    return None;
                };
                converted = true;
                argument
            }
            _ => return Some((expr, converted)),
        };
    }
}

fn bare_name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    path.path()?
        .as_single_name_ref()
        .map(|name| name.text().to_string())
}

fn operand_source(right: &ast::Expr) -> Option<OperandSource> {
    let (inner, _) = without_conversions(right)?;
    if let Some(parameter) = bare_name(&inner) {
        return Some(OperandSource {
            parameter,
            method: None,
        });
    }
    let ast::Expr::MethodCallExpr(call) = inner else {
        return None;
    };
    if call.generic_arg_list().is_some() || call.arg_list()?.args().next().is_some() {
        return None;
    }
    Some(OperandSource {
        parameter: bare_name(&call.receiver()?)?,
        method: Some(call.name_ref()?.text().to_string()),
    })
}

/// Whether `expr` is a primitive number by its own text: a numeric cast or
/// conversion, a number literal, or a parameter of a numeric type.
fn is_primitive_number(expr: &ast::Expr, parameters: &Parameters) -> bool {
    let Some((inner, converted)) = without_conversions(expr) else {
        return false;
    };
    if converted {
        return true;
    }
    if let ast::Expr::Literal(literal) = &inner {
        return matches!(
            literal.kind(),
            ast::LiteralKind::IntNumber(_) | ast::LiteralKind::FloatNumber(_)
        );
    }
    bare_name(&inner).is_some_and(|name| {
        parameters
            .plain
            .iter()
            .any(|parameter| parameter.name == name && is_numeric_type(&parameter.ty))
    })
}

/// The owner's parameters when its body holds no macro call and no nested
/// function. A parameter is listed only when it is a plain immutable name no
/// other pattern in the function binds.
fn plain_parameters(owner_text: &str) -> Option<Parameters> {
    let parse = parse_clean_source_file_memoized(owner_text)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    if function
        .syntax()
        .descendants()
        .skip(1)
        .any(|node| ast::MacroCall::can_cast(node.kind()) || ast::Fn::can_cast(node.kind()))
    {
        return None;
    }
    let bound = |name: &str| {
        function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
            .count()
    };
    let mut plain = Vec::new();
    let mut arity = 0usize;
    for (position, parameter) in function.param_list()?.params().enumerate() {
        arity += 1;
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            continue;
        };
        if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some()
        {
            continue;
        }
        let (Some(name), Some(ty)) = (pattern.name(), parameter.ty()) else {
            continue;
        };
        if bound(&name.text()) == 1 {
            plain.push(Parameter {
                name: name.text().to_string(),
                ty: ty.syntax().text().to_string(),
                position,
            });
        }
    }
    Some(Parameters { arity, plain })
}

/// Whether `argument` names a variant of `ty` for which `ty`'s one method
/// `method` returns the neutral literal: the method's whole body is a
/// `match self` and the first arm that can take the variant is unguarded.
fn variant_method_is_neutral(
    index: &RustIndex,
    ty: &str,
    method: &str,
    argument: &str,
    neutral: Neutral,
) -> bool {
    let argument = argument.trim();
    let mut segments = argument.rsplit("::");
    let (Some(variant), Some(named_ty)) = (segments.next(), segments.next()) else {
        return false;
    };
    if named_ty != ty
        || !variant.starts_with(|ch: char| ch.is_ascii_uppercase())
        || !argument
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':'))
    {
        return false;
    }
    let mut definitions = index.functions().iter().filter(|function| {
        function.name == method
            && !matches!(&function.item.container,
                FunctionContainer::Inherent { self_ty } if self_ty != ty)
    });
    let (Some(definition), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    matches!(
        definition.item.container,
        FunctionContainer::Inherent { .. }
    ) && neutral_match_arm(definition.body.as_str(), ty, variant, neutral).unwrap_or(false)
}

fn neutral_match_arm(body: &str, ty: &str, variant: &str, neutral: Neutral) -> Option<bool> {
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let block = function.body()?;
    if block.statements().next().is_some() {
        return None;
    }
    let ast::Expr::MatchExpr(selection) = block.tail_expr()? else {
        return None;
    };
    if bare_name(&selection.expr()?)? != "self" {
        return None;
    }
    for arm in selection.match_arm_list()?.arms() {
        let pattern = arm.pat()?;
        let alternatives = match pattern {
            ast::Pat::OrPat(alternatives) => alternatives.pats().collect::<Vec<_>>(),
            pattern => vec![pattern],
        };
        for alternative in alternatives {
            let ast::Pat::PathPat(path) = alternative else {
                // A wildcard or a binding may take the variant.
                return None;
            };
            let path = path.syntax().text().to_string();
            let (qualifier, name) = path.rsplit_once("::")?;
            if name != variant {
                continue;
            }
            if arm.guard().is_some() || (qualifier != "Self" && qualifier != ty) {
                return None;
            }
            return Some(neutral.is_written_as(&arm.expr()?.syntax().text().to_string()));
        }
    }
    None
}

#[cfg(test)]
mod tests;
