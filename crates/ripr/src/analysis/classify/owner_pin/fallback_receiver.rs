//! #17345: a changed receiver of a `.unwrap_or(..)` or `.unwrap_or_default()`
//! tail is evaluated on every input and passes on.
//!
//! `from_usize(current + 1).unwrap_or(current)` evaluates its receiver
//! `from_usize(current + 1)` on every input, and returns the receiver's
//! `Some` payload unchanged; only a `None` receiver is replaced by the
//! fallback. So a change inside the receiver reaches the returned value the
//! same way it does through `.unwrap()`, which already counts as a plain
//! call. The fallback argument is different: it is used only when the
//! receiver is `None`, so a change there stays conditional. Whether a
//! related test's input makes the two versions differ is the infection
//! stage's question, not this gate's.

use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasArgList, ast::HasGenericArgs};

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

#[cfg(test)]
mod tests {
    use super::super::{ReturnPathGate, return_path_gate_from};

    fn gate(after: &str, before: &str) -> Option<ReturnPathGate> {
        let body = format!("fn increment(current: usize) -> usize {{\n    {after}\n}}");
        return_path_gate_from(&body, after, Some(before), 1)
    }

    #[test]
    fn a_changed_receiver_of_an_unwrap_or_tail_reaches_the_returned_value() {
        for (after, before) in [
            (
                "from_usize(current + 2).unwrap_or(current)",
                "from_usize(current + 1).unwrap_or(current)",
            ),
            (
                "from_usize(current + 2).unwrap_or_default()",
                "from_usize(current + 1).unwrap_or_default()",
            ),
            // The plain `.unwrap()` twin already read this way.
            (
                "from_usize(current + 2).unwrap()",
                "from_usize(current + 1).unwrap()",
            ),
        ] {
            assert!(
                matches!(gate(after, before), Some(ReturnPathGate::Any)),
                "{after}"
            );
        }
    }

    #[test]
    fn a_changed_fallback_or_closure_stays_conditional() {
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
            // Other skipping combinators keep their reading.
            (
                "from_usize(current + 2).map_or(current, |v| v)",
                "from_usize(current + 1).map_or(current, |v| v)",
            ),
            // `and` discards its receiver's payload.
            (
                "from_usize(current + 2).and(Some(1)).unwrap_or(0)",
                "from_usize(current + 1).and(Some(1)).unwrap_or(0)",
            ),
        ] {
            assert!(gate(after, before).is_none(), "{after}");
        }
    }
}
