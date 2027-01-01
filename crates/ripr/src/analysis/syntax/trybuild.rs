//! Closed syntax of trybuild `TestCases::pass` / `compile_fail` selections
//! (#6646 bounded slice).
//!
//! This is not execution authority: it only names literal fixture paths or
//! globs written in a real integration-test runner that constructs
//! `trybuild::TestCases`.

use super::ra::{LineIndex, parse_rust_string_literal};
use super::{attribute_ignores_test, parse_clean_source_file};
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasName};
use std::collections::BTreeSet;

const MAX_INVOCATIONS: usize = 32;

/// Which trybuild profile the runner selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrybuildProfile {
    Pass,
    CompileFail,
}

/// One `.pass("..")` or `.compile_fail("..")` on a qualified `TestCases` binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrybuildSelection {
    pub(crate) profile: TrybuildProfile,
    /// Literal workspace-relative path/glob, or `None` when the argument is not a string literal.
    pub(crate) pattern: Option<String>,
    pub(crate) line: usize,
}

/// Trybuild fixture selections inside `#[test]` functions that construct
/// `trybuild::TestCases::new()` and call `.pass` / `.compile_fail` on that binding.
/// A function that is `#[ignore]`d or compiled out of every test build selects
/// nothing (#6979). Other ways a call never runs, such as a rebound receiver,
/// are not read.
pub(crate) fn trybuild_selections(source: &str) -> Vec<TrybuildSelection> {
    let Some(parsed) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    if !source.contains("trybuild::TestCases") {
        return Vec::new();
    }
    let lines = LineIndex::new(source);
    let mut selections = Vec::new();
    for function in parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            has_test_attribute(function)
                && !is_left_out_of_a_default_run(function)
                && function_qualifies(function)
        })
    {
        let Some(body) = function.body() else {
            continue;
        };
        let bindings = testcases_bindings(&body);
        if bindings.is_empty() {
            continue;
        }
        for node in body.syntax().descendants() {
            let Some(call) = ast::MethodCallExpr::cast(node) else {
                continue;
            };
            if !receiver_is_testcases_binding(&call, &bindings) {
                continue;
            }
            let method = call
                .name_ref()
                .map(|name| name.text().to_string())
                .unwrap_or_default();
            let Some(profile) = profile_name(Some(method.as_str())) else {
                continue;
            };
            let Some(arg_list) = call.arg_list() else {
                continue;
            };
            let mut args = arg_list.args();
            let Some(first) = args.next() else {
                continue;
            };
            if args.next().is_some() {
                continue;
            }
            let pattern = if let Some(literal) = string_literal_expr(&first) {
                parse_rust_string_literal(literal.as_str()).map(|text| text.replace('\\', "/"))
            } else {
                None
            };
            if let Some(ref literal) = pattern
                && literal.is_empty()
            {
                continue;
            }
            if selections.len() >= MAX_INVOCATIONS {
                continue;
            }
            selections.push(TrybuildSelection {
                profile,
                pattern,
                line: lines.line(call.syntax().text_range().start()),
            });
        }
    }
    selections
}

fn testcases_bindings(body: &ast::BlockExpr) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for stmt in body.statements() {
        let ast::Stmt::LetStmt(let_stmt) = stmt else {
            continue;
        };
        let Some(init) = let_stmt.initializer() else {
            continue;
        };
        if !init
            .syntax()
            .text()
            .to_string()
            .contains("trybuild::TestCases::new")
        {
            continue;
        }
        let Some(pat) = let_stmt.pat() else {
            continue;
        };
        let ast::Pat::IdentPat(ident) = pat else {
            continue;
        };
        if ident.pat().is_some() {
            continue;
        }
        let Some(name) = ident.name() else {
            continue;
        };
        names.insert(name.text().to_string());
    }
    names
}

fn receiver_is_testcases_binding(call: &ast::MethodCallExpr, bindings: &BTreeSet<String>) -> bool {
    let Some(receiver) = call.receiver() else {
        return false;
    };
    let recv = receiver.syntax().text().to_string().replace(' ', "");
    bindings.contains(&recv)
}

fn has_test_attribute(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        attr.syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .any(|ch| ch == '#')
            && attr
                .syntax()
                .text()
                .to_string()
                .replace([' ', '\n', '\t'], "")
                .starts_with("#[test")
    })
}

/// `#[ignore]` on the function, or a `cfg` false in a test build on it or on
/// an enclosing inline module.
fn is_left_out_of_a_default_run(function: &ast::Fn) -> bool {
    let compiled_out = |text: &str| attribute_test_build_availability(text) == Some(false);
    function.attrs().any(|attr| {
        let text = attr.syntax().text().to_string();
        attribute_ignores_test(&text) || compiled_out(&text)
    }) || function
        .syntax()
        .ancestors()
        .filter_map(ast::Module::cast)
        .flat_map(|module| module.attrs())
        .any(|attr| compiled_out(&attr.syntax().text().to_string()))
}

fn function_qualifies(function: &ast::Fn) -> bool {
    let Some(body) = function.body() else {
        return false;
    };
    body.syntax()
        .descendants()
        .filter_map(ast::Path::cast)
        .any(|path| {
            path.syntax()
                .text()
                .to_string()
                .contains("trybuild::TestCases")
        })
        && body
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .any(|call| {
                call.expr()
                    .map(|expr| expr.syntax().text().to_string())
                    .is_some_and(|text| text.contains("trybuild::TestCases::new"))
            })
}

fn profile_name(name: Option<&str>) -> Option<TrybuildProfile> {
    match name? {
        "pass" => Some(TrybuildProfile::Pass),
        "compile_fail" => Some(TrybuildProfile::CompileFail),
        _ => None,
    }
}

#[cfg(test)]
#[path = "trybuild/tests.rs"]
mod tests;

fn string_literal_expr(arg: &ast::Expr) -> Option<String> {
    match arg {
        ast::Expr::Literal(literal) => Some(literal.syntax().text().to_string()),
        ast::Expr::CastExpr(cast) => cast.expr().and_then(|inner| match inner {
            ast::Expr::Literal(literal) => Some(literal.syntax().text().to_string()),
            _ => None,
        }),
        _ => None,
    }
}
