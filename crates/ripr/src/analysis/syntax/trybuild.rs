//! Closed syntax of trybuild `TestCases::pass` / `compile_fail` selections
//! (#6646 bounded slice).
//!
//! This is not execution authority: it only names literal fixture paths or
//! globs written in a real integration-test runner that constructs
//! `trybuild::TestCases`.

use super::parse_clean_source_file;
use super::ra::{LineIndex, parse_rust_string_literal};
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs};

const MAX_INVOCATIONS: usize = 32;

/// Which trybuild profile the runner selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrybuildProfile {
    Pass,
    CompileFail,
}

/// One literal `.pass("..")` or `.compile_fail("..")` in a qualified runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrybuildSelection {
    pub(crate) profile: TrybuildProfile,
    /// Workspace-relative path or glob, normalized to forward slashes.
    pub(crate) pattern: String,
    pub(crate) line: usize,
}

/// Literal trybuild fixture selections inside `#[test]` functions that
/// construct `trybuild::TestCases::new()`.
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
        .filter(|function| has_test_attribute(function) && function_qualifies(function))
    {
        let Some(body) = function.body() else {
            continue;
        };
        for node in body.syntax().descendants() {
            let Some(call) = ast::MethodCallExpr::cast(node) else {
                continue;
            };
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
            let Some(literal) = string_literal_expr(&first) else {
                continue;
            };
            let Some(pattern) = parse_rust_string_literal(literal.as_str()) else {
                continue;
            };
            if pattern.is_empty() || selections.len() >= MAX_INVOCATIONS {
                continue;
            }
            selections.push(TrybuildSelection {
                profile,
                pattern: pattern.replace('\\', "/"),
                line: lines.line(call.syntax().text_range().start()),
            });
        }
    }
    selections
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
