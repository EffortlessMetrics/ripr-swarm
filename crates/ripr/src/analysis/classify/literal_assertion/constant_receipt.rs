//! #18454: a fixed result from a resolved helper cannot carry receiver state
//! into a whole-record equality. Prove both operands and the
//! equality implementation before withholding observation.

use super::{parse_operand, unconditional_statement};
use crate::analysis::classify::{owner_pin, reveal::split_top_level_arguments};
use crate::analysis::facts::{FunctionContainer, OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{UseBinding, name_scopes_for_fn};
use crate::domain::OracleKind;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasAttrs, HasGenericParams, HasName},
};

pub(in crate::analysis::classify) fn compares_constant_helper_receipt(
    test: &TestSummary,
    assertion: &OracleFact,
    receiver_type: &str,
    index: &RustIndex,
    syntax: &owner_pin::OwnerPinSyntax,
) -> bool {
    if assertion.kind != OracleKind::WholeObjectEquality || !assertion.text.contains('{') {
        return false;
    }
    let Some((call, record)) = compared_receipt(test, assertion, index, syntax) else {
        return false;
    };
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let name = callee.syntax().text().to_string();
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let mut helpers = file.functions.iter().filter(|helper| helper.name == name);
    let (Some(helper), None) = (helpers.next(), helpers.next()) else {
        return false;
    };
    if helper.item.container != FunctionContainer::Free
        || !helper.attrs.is_empty()
        || !owner_pin::same_file_free_helper_call_reaches_owner(test, helper, None, index, syntax)
    {
        return false;
    }
    let Some(tree) = index
        .source_syntax
        .get(index, &test.file)
        .and_then(|file| file.tree())
    else {
        return false;
    };
    let Some(function) = tree
        .syntax()
        .children()
        .filter_map(ast::Fn::cast)
        .find(|item| item.name().is_some_and(|n| n.text() == name))
    else {
        return false;
    };
    if function
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
        || function.generic_param_list().is_some()
        || function
            .ret_type()
            .and_then(|ret| ret.ty())
            .is_none_or(|ty| ty.syntax().text() != record.as_str())
        || !value_arguments(&call, &function, receiver_type)
    {
        return false;
    }
    let Some(stmts) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    stmts.statements().next().is_none()
        && stmts.tail_expr().and_then(literal_record).as_ref() == Some(&record)
        && owner_pin::OwnerPinSyntax::assertion_macro_name(&assertion.text).is_some_and(|name| {
            syntax.targeted_macro_binding_is_unambiguous(test, assertion.line, &name, index)
        })
        && resolved_record(&record, test, &file.source, index)
        && owner_pin::derived_fields_compare_by_value(&record, index)
}

/// Walk back only across standalone standard assertions. Each expands into
/// its own expression scope, so it cannot shadow the immutable receipt.
fn compared_receipt(
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
    syntax: &owner_pin::OwnerPinSyntax,
) -> Option<(ast::CallExpr, String)> {
    let statement = unconditional_statement(test, assertion)?;
    let call = statement.descendants().find_map(ast::MacroCall::cast)?;
    let name = call.path()?.as_single_name_ref()?;
    if !matches!(name.text(), "assert_eq" | "assert_ne") {
        return None;
    }
    let tokens = call.token_tree()?.syntax().text().to_string();
    let args = split_top_level_arguments(tokens.get(1..tokens.len().checked_sub(1)?)?)?;
    // A trailing comma or a failure message adds entries after the two
    // compared operands; only `left` and `right` are compared.
    let [left, right, ..] = args.as_slice() else {
        return None;
    };
    let mut preceding = statement.prev_sibling()?;
    let binding = loop {
        if let Some(binding) = ast::LetStmt::cast(preceding.clone()) {
            break binding;
        }
        let intervening = match ast::Stmt::cast(preceding.clone())? {
            ast::Stmt::Item(ast::Item::MacroCall(call)) => call,
            ast::Stmt::ExprStmt(stmt) => match stmt.expr()? {
                ast::Expr::MacroExpr(expr) => expr.macro_call()?,
                _ => return None,
            },
            _ => return None,
        };
        let name = intervening.path()?.as_single_name_ref()?;
        if !matches!(name.text(), "assert" | "assert_eq" | "assert_ne")
            || preceding
                .descendants()
                .any(|node| ast::Attr::can_cast(node.kind()))
        {
            return None;
        }
        let offset = usize::from(preceding.text_range().start());
        let line = test.start_line + test.body.get(..offset)?.matches('\n').count();
        if !syntax.targeted_macro_binding_is_unambiguous(test, line, name.text(), index) {
            return None;
        }
        preceding = preceding.prev_sibling()?;
    };
    let ast::Pat::IdentPat(pat) = binding.pat()? else {
        return None;
    };
    let local = pat.name()?;
    if binding.attrs().next().is_some()
        || binding.ty().is_some()
        || pat.syntax().text() != local.text()
    {
        return None;
    }
    let expected = if left.trim() == local.text() {
        right
    } else if right.trim() == local.text() {
        left
    } else {
        return None;
    };
    let ast::Expr::CallExpr(call) = binding.initializer()? else {
        return None;
    };
    Some((call, literal_record(parse_operand(expected)?)?))
}

fn value_arguments(call: &ast::CallExpr, helper: &ast::Fn, receiver_type: &str) -> bool {
    let (Some(args), Some(params)) = (call.arg_list(), helper.param_list()) else {
        return false;
    };
    let mut args = args.args();
    let mut params = params.params();
    match (args.next(), params.next()) {
        (None, None) => true,
        (Some(ast::Expr::PathExpr(arg)), Some(param)) => {
            args.next().is_none()
                && params.next().is_none()
                && arg.path().is_some_and(|p| p.as_single_name_ref().is_some())
                && param
                    .ty()
                    .is_some_and(|ty| ty.syntax().text() == receiver_type)
                && matches!(
                    param.pat(),
                    Some(ast::Pat::WildcardPat(_) | ast::Pat::IdentPat(_))
                )
        }
        _ => false,
    }
}

fn literal_record(expr: ast::Expr) -> Option<String> {
    let ast::Expr::RecordExpr(record) = expr else {
        return None;
    };
    let name = record.path()?.as_single_name_ref()?.text().to_string();
    let fields = record.record_expr_field_list()?;
    (!record
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
        && fields.spread().is_none()
        && fields.fields().next().is_some()
        && fields
            .fields()
            .all(|f| f.colon_token().is_some() && matches!(f.expr(), Some(ast::Expr::Literal(_)))))
    .then_some(name)
}

/// Bind the record's bare name to its file-root declaration or to a direct
/// import of its declaring library. A same-named external type may run its
/// own comparison, even with identical literal fields.
fn resolved_record(record: &str, test: &TestSummary, source: &str, index: &RustIndex) -> bool {
    let Some(scopes) = name_scopes_for_fn(source, test.start_line, &test.name) else {
        return false;
    };
    let [body, root] = scopes.scopes.as_slice() else {
        return false;
    };
    if body.defines.contains(record)
        || body.block_binds(record)
        || body.imports_of(record).next().is_some()
        || !body.globs.is_empty()
        || !root.globs.is_empty()
        || owner_pin::targeted_type_name_is_unresolved(test, index, record)
    {
        return false;
    }
    let declares_record = |path: &std::path::Path| {
        index
            .source_syntax
            .get(index, path)
            .and_then(|file| file.tree())
            .is_some_and(|tree| {
                tree.syntax()
                    .children()
                    .filter_map(ast::Struct::cast)
                    .any(|s| s.name().is_some_and(|name| name.text() == record))
            })
    };
    let mut imports = root.imports_of(record);
    match (imports.next(), imports.next()) {
        (None, None) => root.defines.contains(record) && declares_record(&test.file),
        (Some(UseBinding::Path(path)), None) if !root.defines.contains(record) => {
            let [krate, name] = path.as_slice() else {
                return false;
            };
            name == record
                && !root.child_modules.contains(krate)
                && root.imports_of(krate).next().is_none()
                && index
                    .member_crates
                    .library_root_files()
                    .is_some_and(|files| {
                        files.iter().any(|p| {
                            index
                                .member_crates
                                .import_names(&test.file, p)
                                .contains(krate)
                                && declares_record(p)
                        })
                    })
        }
        _ => false,
    }
}
