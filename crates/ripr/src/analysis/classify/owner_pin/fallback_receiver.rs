//! #17345: a changed receiver of an `.unwrap_or(..)` or
//! `.unwrap_or_default()` tail reaches the returned value only on inputs
//! where the receiver is `Some`.
//!
//! `from_usize(current + 1).unwrap_or(current)` evaluates its receiver on
//! every input, but returns the receiver's payload only when it is `Some`;
//! a `None` receiver is replaced by the fallback, and then the change is
//! discarded. Unlike `.unwrap()`, whose `None` panics, a passing exact pin
//! may sit on that fallback path (`increment(10) == 10` holds on both
//! versions when both receivers are `None`). So the owner pin credits such
//! a tail only per call: the call's literal arguments give the fallback a
//! known value, and the pinned value must be a literal that differs from
//! it. A passing test then took the `Some` path, where the changed payload
//! is the returned value. Every other shape (a computed fallback, a body
//! with statements, a non-literal pin or argument) withholds the credit.
//! A change in the fallback argument itself is never admitted.

use super::super::boundary_pairing::same_scalar_literal;
use super::super::reveal::split_top_level_arguments;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasArgList, ast::HasGenericArgs, ast::HasName};

/// Whether `ancestor` is an `.unwrap_or(..)` or `.unwrap_or_default()` call
/// reached from its receiver (`child`), with no closure in its arguments.
pub(super) fn receiver_passes_through_fallback(ancestor: &SyntaxNode, child: &SyntaxNode) -> bool {
    let Some(method) = ast::MethodCallExpr::cast(ancestor.clone()) else {
        return false;
    };
    let named = method.name_ref().is_some_and(|name| {
        let name = name.text();
        name == "unwrap_or" || name == "unwrap_or_default"
    });
    named
        && method
            .receiver()
            .is_some_and(|receiver| receiver.syntax() == child)
        && method.generic_arg_list().is_none()
        && method.arg_list().is_some_and(|arguments| {
            !arguments
                .syntax()
                .descendants()
                .any(|node| ast::ClosureExpr::can_cast(node.kind()))
        })
}

/// The value a fallback tail returns on a `None` receiver, as far as a
/// call's literal arguments fix it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) enum FallbackValue {
    /// A literal fallback (`unwrap_or(0)`), or the default of a primitive
    /// integer or `bool` return (`unwrap_or_default()`).
    Literal(String),
    /// The owner's parameter at this position, passed unchanged
    /// (`unwrap_or(current)`).
    Parameter(usize),
}

/// The fallback of `tail_call` (the owner's whole tail), when the owner body
/// is that tail alone and the fallback is a literal, a parameter, or the
/// default of a primitive integer or `bool` return type.
pub(super) fn fallback_value(body: &str, tail_call: &SyntaxNode) -> Option<FallbackValue> {
    let method = ast::MethodCallExpr::cast(tail_call.clone())?;
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    // A statement before the tail could rebind a parameter the fallback names.
    if function.body()?.stmt_list()?.statements().next().is_some() {
        return None;
    }
    let mut parameters = Vec::new();
    for parameter in function.param_list()?.params() {
        // A plain name only: `ref`, `mut` or `name @ pattern` refuses.
        let ast::Pat::IdentPat(pat) = parameter.pat()? else {
            return None;
        };
        let name = pat.name()?.text().to_string();
        if pat.syntax().text().to_string().trim() != name {
            return None;
        }
        parameters.push(name);
    }
    let name = method.name_ref()?.text().to_string();
    if name == "unwrap_or_default" {
        let returned = function.ret_type()?.ty()?.syntax().text().to_string();
        return match returned.trim() {
            "bool" => Some(FallbackValue::Literal("false".to_string())),
            ty if is_primitive_integer(ty) => Some(FallbackValue::Literal("0".to_string())),
            _ => None,
        };
    }
    let mut arguments = method.arg_list()?.args();
    let (Some(fallback), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let text = fallback.syntax().text().to_string();
    let text = text.trim();
    if is_scalar_literal(text) {
        return Some(FallbackValue::Literal(text.to_string()));
    }
    parameters
        .iter()
        .position(|parameter| parameter == text)
        .map(FallbackValue::Parameter)
}

impl FallbackValue {
    /// Whether the exact pin `expected` on `call` shows the call took the
    /// `Some` path: both are literals, and `expected` is not the fallback's
    /// value for the call's arguments.
    pub(super) fn pin_avoids_fallback(&self, name: &str, call: &str, expected: &str) -> bool {
        let expected = expected.trim();
        if !is_scalar_literal(expected) {
            return false;
        }
        let fallback = match self {
            Self::Literal(value) => value.clone(),
            Self::Parameter(position) => {
                let Some(arguments) = call_arguments(call, name) else {
                    return false;
                };
                match arguments.get(*position) {
                    Some(argument) if is_scalar_literal(argument) => argument.to_string(),
                    _ => return false,
                }
            }
        };
        !same_scalar_literal(expected, &fallback)
            && !same_scalar_literal(&fallback, expected)
            && kinds_match(expected, &fallback)
    }
}

/// The argument texts of the call of `name` that ends `call`
/// (`increment(10)`, `pkg::increment(10)`).
fn call_arguments<'a>(call: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let call = call.trim();
    let inner = call.strip_suffix(')')?;
    let open = call.find('(')?;
    let callee = call[..open].trim();
    let leaf = callee.rsplit("::").next()?;
    if leaf != name {
        return None;
    }
    let inner = inner.get(open + 1..)?;
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    Some(
        split_top_level_arguments(inner)?
            .into_iter()
            .map(str::trim)
            .collect(),
    )
}

/// A decimal integer literal (with an optional sign, `_` separators or a
/// type suffix) or `true`/`false`.
fn is_scalar_literal(text: &str) -> bool {
    matches!(text, "true" | "false")
        || super::super::boundary_pairing::decimal_integer_value(text).is_some()
}

/// Both texts are booleans, or both are integers: a boolean pin against an
/// integer fallback shows nothing.
fn kinds_match(left: &str, right: &str) -> bool {
    let boolean = |text: &str| matches!(text, "true" | "false");
    boolean(left) == boolean(right)
}

fn is_primitive_integer(ty: &str) -> bool {
    matches!(
        ty,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
    )
}

#[cfg(test)]
mod tests {
    use super::super::{ReturnPathGate, return_path_gate_from};
    use super::FallbackValue;

    fn body(after: &str) -> String {
        format!("fn increment(current: usize) -> usize {{\n    {after}\n}}")
    }

    fn gate(after: &str, before: &str) -> Option<ReturnPathGate> {
        return_path_gate_from(&body(after), after, Some(before), 1)
    }

    fn fallback(after: &str, before: &str) -> Option<FallbackValue> {
        match gate(after, before) {
            Some(ReturnPathGate::FallbackReceiver(fallback)) => Some(fallback),
            _ => None,
        }
    }

    #[test]
    fn a_changed_receiver_of_an_unwrap_or_tail_reads_its_fallback() {
        assert_eq!(
            fallback(
                "from_usize(current + 2).unwrap_or(current)",
                "from_usize(current + 1).unwrap_or(current)",
            ),
            Some(FallbackValue::Parameter(0))
        );
        assert_eq!(
            fallback(
                "from_usize(current + 2).unwrap_or(7)",
                "from_usize(current + 1).unwrap_or(7)",
            ),
            Some(FallbackValue::Literal("7".to_string()))
        );
        assert_eq!(
            fallback(
                "from_usize(current + 2).unwrap_or_default()",
                "from_usize(current + 1).unwrap_or_default()",
            ),
            Some(FallbackValue::Literal("0".to_string()))
        );
        // The plain `.unwrap()` twin keeps its unconditional reading.
        assert!(matches!(
            gate(
                "from_usize(current + 2).unwrap()",
                "from_usize(current + 1).unwrap()"
            ),
            Some(ReturnPathGate::Any)
        ));
    }

    #[test]
    fn a_pin_credits_only_a_literal_that_is_not_the_fallback() {
        let parameter = FallbackValue::Parameter(0);
        // `from_usize(4)` is `Some(4)`: the pin `4` is not the fallback `3`.
        assert!(parameter.pin_avoids_fallback("increment", "increment(3)", "4"));
        assert!(parameter.pin_avoids_fallback("increment", "pkg::increment(3)", "4"));
        // #17345 review: `increment(10) == 10` holds on the fallback path of
        // both versions, so it shows nothing about the changed receiver.
        assert!(!parameter.pin_avoids_fallback("increment", "increment(10)", "10"));
        assert!(!parameter.pin_avoids_fallback("increment", "increment(10)", "10usize"));
        // A computed argument or pin, or another kind, withholds the credit.
        assert!(!parameter.pin_avoids_fallback("increment", "increment(n)", "4"));
        assert!(!parameter.pin_avoids_fallback("increment", "increment(3)", "four()"));
        assert!(!parameter.pin_avoids_fallback("increment", "increment(3)", "true"));
        assert!(!parameter.pin_avoids_fallback("other", "increment(3)", "4"));
        let literal = FallbackValue::Literal("0".to_string());
        assert!(literal.pin_avoids_fallback("increment", "increment(3)", "4"));
        assert!(!literal.pin_avoids_fallback("increment", "increment(9)", "0"));
    }

    #[test]
    fn a_changed_fallback_closure_or_unread_fallback_is_not_admitted() {
        for (after, before) in [
            // The fallback is returned only when the receiver is `None`.
            (
                "from_usize(current + 1).unwrap_or(current + 1)",
                "from_usize(current + 1).unwrap_or(current)",
            ),
            // A closure beside the change may skip or transform it.
            (
                "from_usize(current + 2).unwrap_or_else(|| current)",
                "from_usize(current + 1).unwrap_or_else(|| current)",
            ),
            (
                "from_usize(current + 2).map_or(current, |v| v)",
                "from_usize(current + 1).map_or(current, |v| v)",
            ),
            // `and` discards its receiver's payload.
            (
                "from_usize(current + 2).and(Some(1)).unwrap_or(0)",
                "from_usize(current + 1).and(Some(1)).unwrap_or(0)",
            ),
            // The fallback tail is not the whole returned value.
            (
                "from_usize(current + 2).unwrap_or(current) + 1",
                "from_usize(current + 1).unwrap_or(current) + 1",
            ),
            // A computed fallback has no value a call's arguments fix.
            (
                "from_usize(current + 2).unwrap_or(current * 2)",
                "from_usize(current + 1).unwrap_or(current * 2)",
            ),
        ] {
            assert!(
                !matches!(
                    gate(after, before),
                    Some(ReturnPathGate::Any | ReturnPathGate::FallbackReceiver(_))
                ),
                "{after}"
            );
        }
    }
}
