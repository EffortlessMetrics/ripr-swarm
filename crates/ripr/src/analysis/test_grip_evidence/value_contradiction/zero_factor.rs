//! Whether every related test evaluates a changed two-factor product at a
//! zero factor (#19699, RIPR-SPEC-0197). `unit * qty` rewritten as
//! `qty * unit` is the same value everywhere, so the same-value fold has no
//! separating input to ask for and keeps the credit. A test whose every owner
//! call passes a literal zero for one factor still never evaluates the product
//! at a value that depends on the other factor: both versions are zero there
//! whatever else the call passes. Withhold only: every unread shape is `false`
//! and keeps today's reading.

use super::{body_declares_same_name_fn, code_name_tokens};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasGenericArgs, ast::HasName};

pub(super) const INTEGER_TYPES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// True when `before` and `after` are each a product of exactly two plain
/// factors, at least one related test names `owner`, and every mention of
/// `owner` in every such test is a call that passes a literal zero for an
/// integer parameter that is a factor of both products.
///
/// Two factors only: a zero factor then makes the whole product zero with no
/// intermediate result, so neither version can overflow or evaluate anything
/// but names and literals on the way.
pub(in crate::analysis) fn every_call_zeroes_a_factor_of_the_product(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    tests: &[&TestSummary],
) -> bool {
    if before == after || owner.body.matches(after).count() != 1 {
        return false;
    }
    let (Some(old), Some(new)) = (product_factors(before), product_factors(after)) else {
        return false;
    };
    let Some(parameters) = integer_parameters(owner.body.as_str()) else {
        return false;
    };
    let zeroing: Vec<usize> = parameters
        .names
        .iter()
        .filter(|(name, _)| old.contains(name) && new.contains(name))
        .map(|(_, position)| *position)
        .collect();
    if zeroing.is_empty() {
        return false;
    }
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
        let Some(calls) = owner_calls(test.body.as_str(), &owner.name, false) else {
            return false;
        };
        let every_call_zeroes = calls.iter().all(|arguments| {
            arguments.len() == parameters.arity
                && zeroing.iter().any(|position| {
                    arguments
                        .get(*position)
                        .is_some_and(|argument| is_zero_literal(argument))
                })
        });
        if !every_call_zeroes {
            return false;
        }
    }
    named
}

/// The two factors of `text` when it is `a * b` and each side is a bare name
/// or an integer literal.
fn product_factors(text: &str) -> Option<[String; 2]> {
    let wrapped = format!("fn changed() {{ {} }}", text.trim());
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let ast::Expr::BinExpr(product) = body.tail_expr()? else {
        return None;
    };
    if !matches!(
        product.op_kind()?,
        ast::BinaryOp::ArithOp(ast::ArithOp::Mul)
    ) {
        return None;
    }
    Some([
        plain_factor(&product.lhs()?)?,
        plain_factor(&product.rhs()?)?,
    ])
}

/// `expr` as text when it is a bare identifier or an integer literal.
fn plain_factor(expr: &ast::Expr) -> Option<String> {
    match expr {
        ast::Expr::PathExpr(path) => {
            let path = path.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            let segment = path.segment()?;
            if segment.generic_arg_list().is_some() {
                return None;
            }
            Some(segment.name_ref()?.text().to_string())
        }
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::IntNumber(_) => Some(literal.syntax().text().to_string()),
            _ => None,
        },
        _ => None,
    }
}

struct IntegerParameters {
    /// How many parameters the owner takes.
    arity: usize,
    /// Each integer parameter that keeps its argument's value for the whole
    /// body, with its position.
    names: Vec<(String, usize)>,
}

/// The owner's integer parameters when it is a free function whose body
/// holds no macro call. A parameter counts only when it is declared as a
/// plain immutable name of a primitive integer type and no other pattern in
/// the function binds that name, so the name is the argument everywhere.
fn integer_parameters(owner_text: &str) -> Option<IntegerParameters> {
    let parse = parse_clean_source_file_memoized(owner_text)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let list = function.param_list()?;
    if list.self_param().is_some()
        || function
            .syntax()
            .descendants()
            .any(|node| ast::MacroCall::can_cast(node.kind()))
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
    let mut names = Vec::new();
    let mut arity = 0usize;
    for (position, parameter) in list.params().enumerate() {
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
        let ty = ty.syntax().text().to_string();
        if INTEGER_TYPES.contains(&ty.trim()) && bound(name.text()) == 1 {
            names.push((name.text().to_string(), position));
        }
    }
    Some(IntegerParameters { arity, names })
}

/// The argument lists of every mention of `owner_name` in the code of
/// `body`, or `None` when a mention is not a plain call: a method call
/// (unless `method`), a turbofish, a function value, or a path with a segment
/// that is not a plain identifier.
pub(super) fn owner_calls(body: &str, owner_name: &str, method: bool) -> Option<Vec<Vec<String>>> {
    let masked = mask_comments_and_strings(body);
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut calls = Vec::new();
    let mut from = 0usize;
    while let Some(found) = masked.get(from..).and_then(|rest| rest.find(owner_name)) {
        let start = from + found;
        let end = start + owner_name.len();
        from = end;
        let before = masked.get(..start)?;
        let after = masked.get(end..)?;
        if before.chars().next_back().is_some_and(is_ident)
            || after.chars().next().is_some_and(is_ident)
        {
            continue;
        }
        let lead = before.trim_end();
        if lead.ends_with('.') && !method {
            return None;
        }
        if let Some(path) = lead.strip_suffix("::") {
            let qualifier = path
                .rsplit(|ch: char| !(is_ident(ch) || ch == ':'))
                .next()
                .unwrap_or_default();
            let qualifier = qualifier.strip_prefix("::").unwrap_or(qualifier);
            let plain = |segment: &str| {
                !segment.is_empty() && !segment.starts_with(|ch: char| ch.is_ascii_digit())
            };
            if path.trim_end().ends_with('>') || !qualifier.split("::").all(plain) {
                return None;
            }
        }
        let arguments = after.trim_start().strip_prefix('(')?;
        calls.push(split_arguments(arguments)?);
    }
    Some(calls)
}

/// The top-level arguments of a call whose text after `(` is `text`.
fn split_arguments(text: &str) -> Option<Vec<String>> {
    let mut depth = 0usize;
    let mut arguments = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' => {
                // A trailing comma leaves an empty last piece.
                if !current.trim().is_empty() {
                    arguments.push(current.trim().to_string());
                }
                return Some(arguments);
            }
            ']' | '}' => return None,
            ',' if depth == 0 => {
                arguments.push(current.trim().to_string());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    None
}

/// An integer literal whose value is zero, with an optional type suffix.
fn is_zero_literal(argument: &str) -> bool {
    let text = argument.trim();
    let digits = INTEGER_TYPES
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .unwrap_or(text);
    let digits = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0o"))
        .or_else(|| digits.strip_prefix("0b"))
        .unwrap_or(digits);
    digits.contains('0') && digits.chars().all(|ch| ch == '0' || ch == '_')
}

#[cfg(test)]
mod tests;
