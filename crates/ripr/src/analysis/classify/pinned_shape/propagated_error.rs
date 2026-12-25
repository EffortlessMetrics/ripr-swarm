//! #20932: the changed line calls `callee(..)?` and a test pins the exact
//! `Err(..)` the owner returns.
//!
//! The pinned error is one `callee` builds, so the input runs the changed call
//! and the test already does what the usual advice asks for. Whether the
//! changed arguments alter that error depends on `callee`, which ripr does not
//! evaluate: the finding is withheld, never credited. An error the owner
//! builds itself, or one another `?` can return, does not show that the
//! changed call ran, so its gap stays.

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

/// The free function whose `?` holds the changed line, when every `?` of the
/// owner, nested functions and closures included, is on a call of it.
pub(super) fn changed_callee(owner: &FunctionFact, line_index: usize) -> Option<String> {
    let line = line_range(&owner.body, line_index)?;
    let parse = parse_clean_source_file(&owner.body)?;
    let mut callee: Option<String> = None;
    let mut changed = false;
    for tried in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::TryExpr::cast)
    {
        let ast::Expr::CallExpr(call) = tried.expr()? else {
            return None;
        };
        let ast::Expr::PathExpr(path) = call.expr()? else {
            return None;
        };
        let name = path.path()?.segment()?.name_ref()?.text().to_string();
        if callee.as_ref().is_some_and(|known| *known != name) {
            return None;
        }
        callee = Some(name);
        changed |= call.arg_list().is_some_and(|args| {
            let range = args.syntax().text_range();
            usize::from(range.start()) < line.end && line.start < usize::from(range.end())
        });
    }
    callee.filter(|_| changed)
}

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
    let Some(callee_body) = callee_body(owner, line_index, index) else {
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
                        })
                };
                pins(left, right) || pins(right, left)
            })
    })
}

/// The changed callee's body, when one indexed function has its name.
fn callee_body(owner: &FunctionFact, line_index: usize, index: &RustIndex) -> Option<String> {
    let callee = changed_callee(owner, line_index)?;
    let mut named = index
        .functions()
        .iter()
        .filter(|function| function.name == callee);
    let only = named.next()?;
    named.next().is_none().then(|| only.body.to_string())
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
