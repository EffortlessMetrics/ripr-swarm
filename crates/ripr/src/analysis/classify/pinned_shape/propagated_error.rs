//! #20932: the changed line calls `callee(..)?` and a test pins the exact
//! `Err(..)` the owner returns.
//!
//! The pinned error is one `callee` builds, so the input runs the changed call
//! and the test already does what the usual advice asks for. Whether the
//! changed arguments alter that error depends on `callee`, which ripr does not
//! evaluate: the finding is withheld, never credited. An error the owner
//! builds itself, or one another call can return, does not show that the
//! changed call ran, so its gap stays. A second call of `callee` is such a
//! call: `parse(a)?` before the changed `parse(b.trim())?` can return first.

use super::{
    assertion_runs_unconditionally, contains_name, degenerate_input, is_ignored, is_whole_call,
    line_range,
};
use crate::analysis::classify::reveal::assertion_comparison_operands;
use crate::analysis::facts::{FunctionFact, TestFact};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis::test_grip_evidence::text_calls;
use crate::domain::OracleStrength;
use ra_ap_syntax::{AstNode, ast, ast::HasArgList};

/// The free function whose call holds the changed line, when that call carries
/// the owner's only `?`, nested functions and closures included.
pub(super) fn changed_callee(owner: &FunctionFact, line_index: usize) -> Option<String> {
    let line = line_range(&owner.body, line_index)?;
    let parse = parse_clean_source_file(&owner.body)?;
    let mut tries = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::TryExpr::cast);
    let ast::Expr::CallExpr(call) = tries.next()?.expr()? else {
        return None;
    };
    if tries.next().is_some() {
        return None;
    }
    let changed = call.arg_list().is_some_and(|args| {
        let range = args.syntax().text_range();
        usize::from(range.start()) < line.end && line.start < usize::from(range.end())
    });
    called_name(&call).filter(|_| changed)
}

/// Whether the old line already holds the whole call the owner's `?` is on:
/// `Ok(half(x)? / 2)` to `Ok(half(x)? >> 1)` changes what follows a success, so
/// the pinned error is the same on both versions and the gap is real.
pub(super) fn call_is_unchanged(owner: &FunctionFact, before: Option<&str>) -> bool {
    let without_space = |text: &str| text.split_whitespace().collect::<String>();
    let call = parse_clean_source_file(&owner.body).and_then(|parse| {
        let tried = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::TryExpr::cast)?;
        Some(without_space(&tried.syntax().text().to_string()))
    });
    call.zip(before)
        .is_some_and(|(call, before)| without_space(before).contains(&call))
}

/// The last segment of the path a call names.
fn called_name(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    Some(path.path()?.segment()?.name_ref()?.text().to_string())
}

/// Whether some other call in the owner may produce the pinned error: a second
/// call of `callee`, or a call of a workspace function or method that names
/// the variant or returns a `Result`. A macro that is not a known one may
/// return it too.
fn another_call_may_build_it(
    owner: &FunctionFact,
    callee: &str,
    variant: &str,
    index: &RustIndex,
) -> bool {
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return true;
    };
    let mut callee_calls = 0_usize;
    parse.tree().syntax().descendants().any(|node| {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            return call
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .is_none_or(|name| !PLAIN_MACROS.contains(&name.text()));
        }
        let called = ast::CallExpr::cast(node.clone())
            .and_then(|call| called_name(&call))
            .or_else(|| {
                let call = ast::MethodCallExpr::cast(node)?;
                Some(call.name_ref()?.text().to_string())
            });
        let Some(called) = called else {
            return false;
        };
        if called == callee {
            callee_calls += 1;
            return callee_calls > 1;
        }
        index
            .functions()
            .iter()
            .filter(|function| function.name == called)
            .any(|function| {
                let signature = function.body.split('{').next().unwrap_or_default();
                signature.contains("Result") || contains_name(&function.body, variant)
            })
    })
}

/// Standard macros that never return from the function around them.
const PLAIN_MACROS: [&str; 6] = [
    "assert",
    "debug_assert",
    "debug_assert_eq",
    "format",
    "println",
    "vec",
];

/// Whether `test` pins the owner's whole call to an `Err(..)` holding a variant
/// that the changed callee names and the owner does not.
pub(super) fn pins_the_error(
    test: &TestFact,
    owner: &FunctionFact,
    line_index: usize,
    index: &RustIndex,
) -> bool {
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
    let Some((callee, callee_body)) = callee_body(owner, line_index, index) else {
        return false;
    };
    test.assertions.iter().any(|assertion| {
        assertion.strength == OracleStrength::Strong
            && assertion.text.trim_start().starts_with("assert_eq!")
            && assertion_runs_unconditionally(&test.body, &assertion.text)
            && assertion_comparison_operands(&assertion.text).is_some_and(|[left, right]| {
                let pins = |call: &str, other: &str| {
                    text_calls(call, &owner.name)
                        && is_whole_call(call, &owner.name)
                        && !degenerate_input(call)
                        && !contains_name(other, &owner.name)
                        && error_variant(other).is_some_and(|variant| {
                            contains_name(&callee_body, &variant)
                                && !contains_name(&owner.body, &variant)
                                && !another_call_may_build_it(owner, &callee, &variant, index)
                        })
                };
                pins(left, right) || pins(right, left)
            })
    })
}

/// The changed callee's name and body, when one indexed function has its name.
fn callee_body(
    owner: &FunctionFact,
    line_index: usize,
    index: &RustIndex,
) -> Option<(String, String)> {
    let callee = changed_callee(owner, line_index)?;
    let mut named = index
        .functions()
        .iter()
        .filter(|function| function.name == callee);
    let only = named.next()?;
    let body = only.body.to_string();
    named.next().is_none().then_some((callee, body))
}

/// `Bad` of `Err(E::Bad { .. })`, `Err(E::Bad(..))` or `Err(E::Bad)`.
fn error_variant(expected: &str) -> Option<String> {
    let inner = expected.trim().strip_prefix("Err")?.trim_start();
    let inner = inner.strip_prefix('(')?.trim_start();
    let path = inner
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == ':'))
        .next()?;
    let variant = path.rsplit("::").next()?;
    variant
        .starts_with(|ch: char| ch.is_uppercase())
        .then(|| variant.to_string())
}
