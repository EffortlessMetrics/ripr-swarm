//! A projection on a value constructed inside an assertion can reuse the
//! spelling of the test's owner-result binding (#16551). Only drop the
//! assertion when every compared operand is accounted for.

use super::{is_unconditional_statement, parse_operand};
use crate::analysis::classify::{
    builder_override::OwnerCall, related_tests::is_primitive_type_qualifier,
};
use crate::analysis::extract::assertion_compared_operands;
use crate::analysis::facts::{OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{
    fn_signature::local_type_equality, name_scopes_for_fn, parse_clean_source_file,
};
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasLoopBody, HasName},
};

pub(in crate::analysis) fn compares_fresh_field_projection(
    probe: &Probe,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> bool {
    let text = &assertion.text;
    if !matches!(
        probe.family,
        ProbeFamily::FieldConstruction | ProbeFamily::ReturnValue
    ) || !text.contains('.')
    {
        return false;
    }
    let Some(operands) = assertion_compared_operands(text) else {
        return false;
    };
    if !(text.contains('|') || text.contains("=>")) {
        return test.body.contains("for ")
            && compares_fresh_loop_field(&operands, probe, test, assertion, index);
    }
    let mut projected = false;
    operands.iter().all(|operand| {
        let Some(expr) = parse_operand(operand).and_then(ungroup) else {
            return false;
        };
        if matches!(expr, ast::Expr::Literal(_)) {
            return true;
        }
        let Some((source, field)) = projection(expr) else {
            return false;
        };
        projected = true;
        super::super::reveal::contains_as_whole_word(&probe.expression, &field)
            && constructed_field(source, &field, test, index)
    }) && projected
        && is_unconditional_statement(test, assertion)
}

/// A loop can introduce a receiver with no preceding `let` of that name.
/// Ensure the array actually feeds this assertion's binding, with no
/// intervening statement able to replace its value or mutate the field.
fn compares_fresh_loop_field(
    operands: &[String],
    probe: &Probe,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> bool {
    let Some((binding, array)) = literal_array_at_assertion(test, assertion) else {
        return false;
    };
    let mut projected = false;
    operands.iter().all(|operand| {
        let Some(expr) = parse_operand(operand).and_then(ungroup) else {
            return false;
        };
        if matches!(expr, ast::Expr::Literal(_)) {
            return true;
        }
        let Some(field) = projected_field(binding.clone(), expr) else {
            return false;
        };
        projected = true;
        super::super::reveal::contains_as_whole_word(&probe.expression, &field)
            && array
                .exprs()
                .all(|entry| constructed_field(entry, &field, test, index))
    }) && projected
}

fn literal_array_at_assertion(
    test: &TestSummary,
    assertion: &OracleFact,
) -> Option<(ast::Pat, ast::ArrayExpr)> {
    let body = test.body.as_str();
    let text = assertion.text.trim().trim_end_matches(';');
    let mut positions = body.match_indices(text);
    let (offset, _) = positions.next()?;
    if positions.next().is_some()
        || test
            .start_line
            .saturating_add(body[..offset].matches('\n').count())
            != assertion.line
    {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let top = function.body()?.stmt_list()?;
    let expressions = top
        .statements()
        .filter_map(|stmt| match stmt {
            ast::Stmt::ExprStmt(expression) => expression.expr(),
            _ => None,
        })
        .chain(top.tail_expr());
    for expression in expressions {
        let ast::Expr::ForExpr(table) = expression else {
            continue;
        };
        let list = table.loop_body()?.stmt_list()?;
        let first = list
            .statements()
            .next()
            .map(|s| s.syntax().clone())
            .or_else(|| list.tail_expr().map(|e| e.syntax().clone()));
        if !first.is_some_and(|first| {
            usize::from(first.text_range().start()) == offset
                && first.text().to_string().trim_end_matches(';') == text
        }) {
            continue;
        }
        let ast::Expr::ArrayExpr(array) = table.iterable()? else {
            return None;
        };
        if array.semicolon_token().is_none() && array.exprs().next().is_some() {
            return Some((table.pat()?, array));
        }
    }
    None
}

fn ungroup(mut expr: ast::Expr) -> Option<ast::Expr> {
    while let ast::Expr::ParenExpr(paren) = expr {
        expr = paren.expr()?;
    }
    Some(expr)
}

fn only<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

/// Return the source fed to a simple binder and the field it projects.
/// A captured outer receiver, guard, second input or computed fallback
/// can observe the owner independently.
fn projection(expr: ast::Expr) -> Option<(ast::Expr, String)> {
    match expr {
        ast::Expr::CallExpr(call) => {
            let ast::Expr::ClosureExpr(closure) = ungroup(call.expr()?)? else {
                return None;
            };
            let input = only(call.arg_list()?.args())?;
            let binder = only(closure.param_list()?.params())?.pat()?;
            Some((ungroup(input)?, projected_field(binder, closure.body()?)?))
        }
        ast::Expr::MatchExpr(matched) => {
            let ast::Expr::CallExpr(wrapped) = ungroup(matched.expr()?)? else {
                return None;
            };
            let constructor = wrapped.expr()?;
            let input = only(wrapped.arg_list()?.args())?;
            let mut field = None;
            for arm in matched.match_arm_list()?.arms() {
                if arm.guard().is_some() {
                    return None;
                }
                let value = ungroup(arm.expr()?)?;
                if matches!(value, ast::Expr::Literal(_)) {
                    continue;
                }
                let ast::Pat::TupleStructPat(pattern) = arm.pat()? else {
                    return None;
                };
                if pattern.path()?.syntax().text() != constructor.syntax().text() {
                    return None;
                }
                let read = projected_field(only(pattern.fields())?, value)?;
                if field.as_ref().is_some_and(|prior| prior != &read) {
                    return None;
                }
                field = Some(read);
            }
            Some((ungroup(input)?, field?))
        }
        _ => None,
    }
}

fn projected_field(pattern: ast::Pat, value: ast::Expr) -> Option<String> {
    let ast::Pat::IdentPat(binding) = pattern else {
        return None;
    };
    let value = match ungroup(value)? {
        ast::Expr::BlockExpr(block) => {
            let list = block.stmt_list()?;
            if list.statements().next().is_some() {
                return None;
            }
            list.tail_expr()?
        }
        other => other,
    };
    let ast::Expr::FieldExpr(read) = ungroup(value)? else {
        return None;
    };
    if ungroup(read.expr()?)?.syntax().text() != binding.name()?.text() {
        return None;
    }
    Some(read.name_ref()?.text().to_string())
}

fn constructed_field(
    source: ast::Expr,
    field: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    match source {
        ast::Expr::RecordExpr(record) => record.record_expr_field_list().is_some_and(|fields| {
            fields.spread().is_none()
                && fields
                    .fields()
                    .all(|entry| matches!(entry.expr(), Some(ast::Expr::Literal(_))))
                && fields
                    .fields()
                    .any(|entry| entry.name_ref().is_some_and(|name| name.text() == field))
        }),
        ast::Expr::CallExpr(call) => {
            let Some(ast::Expr::PathExpr(path)) = call.expr() else {
                return false;
            };
            let path = path.syntax().text().to_string();
            call.arg_list()
                .is_some_and(|args| args.args().next().is_none())
                && path
                    .strip_suffix("::default")
                    .is_some_and(|ty| local_derived_default(ty, field, test, index))
        }
        _ => false,
    }
}

/// An inherent or hand-written default can call the owner. Only admit the
/// same-file record's derived default on primitive fields.
fn local_derived_default(ty: &str, field: &str, test: &TestSummary, index: &RustIndex) -> bool {
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let Some(item) = local_type_equality(&file.source, ty) else {
        return false;
    };
    let Some(scopes) = name_scopes_for_fn(&file.source, test.start_line, &test.name) else {
        return false;
    };
    // Anchor the record in file scope. A test-local alias or a same-named
    // import may have a completely different default implementation.
    let Some(parse) = parse_clean_source_file(&file.source) else {
        return false;
    };
    let top_level_record = parse
        .tree()
        .syntax()
        .children()
        .filter_map(ast::Struct::cast)
        .any(|record| record.name().is_some_and(|name| name.text() == ty));
    let Some((_, inner_scopes)) = scopes.scopes.split_last() else {
        return false;
    };
    let type_or_derive_shadowed = inner_scopes.iter().any(|scope| scope.defines.contains(ty))
        || scopes.scopes.iter().any(|scope| {
            ["Default"]
                .into_iter()
                .chain(item.fields.iter().map(|f| f.ty.as_str()))
                .any(|name| {
                    scope.defines.contains(name)
                        || scope.imports_of(name).next().is_some()
                        || scope.block_bindings.contains(name)
                })
        });
    top_level_record
        && !type_or_derive_shadowed
        && !item.generic_params
        && !item.other_attributes
        && !item.qualified_derives
        && item.derives.iter().any(|d| d == "Default")
        && item.fields.iter().any(|f| f.name.as_deref() == Some(field))
        && item
            .fields
            .iter()
            .all(|f| !f.has_attributes && is_primitive_type_qualifier(&f.ty))
        && scopes.scopes.iter().all(|scope| {
            scope.imports_of(ty).next().is_none()
                && !scope.block_bindings.contains(ty)
                && !scope.block_globs
                && scope
                    .globs
                    .iter()
                    .all(|path| path.as_deref().is_some_and(|parts| parts == ["super"]))
        })
        && !index.functions().iter().any(|f| {
            f.name == "default"
                && OwnerCall::from_symbol(&f.id.0).is_some_and(|call| call.impl_type() == Some(ty))
        })
}
