//! A same-file wrapper may bind its inputs before asserting on the bindings.
//! It can withdraw a false absence report without lending the call an oracle.

use super::{
    call_arguments, expr_fragment_names, leading_operands, substitute_fragments,
    test_holds_use_item, top_level_arguments,
};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::extract::lines_touching_unreached;
use crate::analysis::facts::{RustIndex, TestFact};
use crate::analysis::syntax::{LocalMacroCall, parse_clean_source_file};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasName},
};
use std::collections::BTreeSet;

pub(crate) fn unread_bound_assertion_macro(test: &TestFact, index: &RustIndex) -> Option<String> {
    if !test.body.contains('!') || test_holds_use_item(test) {
        return None;
    }
    let file = index.files().get(&test.file)?;
    if file.used_lexical_fallback || !file.source.contains("macro_rules") {
        return None;
    }
    let snapshot = index.source_syntax.get(index, &test.file)?;
    let calls = snapshot.local_macro_calls();
    if calls.is_empty() {
        return None;
    }
    let dead = lines_touching_unreached(&test.body)?;
    let syntax = OwnerPinSyntax::default();
    calls.iter().find_map(|call| {
        if call.function != test.name
            || call.start_line < test.start_line
            || call.end_line > test.end_line
            || (call.start_line..=call.end_line)
                .any(|line| dead.contains(&(line - test.start_line)))
        {
            return None;
        }
        let assertion = bound_assertion(call)?;
        syntax
            .targeted_macro_binding_is_unambiguous(test, call.start_line, &assertion, index)
            .then(|| call.macro_name.clone())
    })
}

fn bound_assertion(call: &LocalMacroCall) -> Option<String> {
    let [arm] = call.arms.as_slice() else {
        return None;
    };
    let names = expr_fragment_names(&arm.matcher)?;
    let arguments = top_level_arguments(call_arguments(&call.text)?);
    if names.is_empty() || names.len() != arguments.len() {
        return None;
    }
    // A plain value cannot return or panic before the assertion is reached.
    if !arguments.iter().all(|argument| {
        operand(argument)
            .is_some_and(|expr| matches!(expr, ast::Expr::Literal(_)) || bare_path(&expr).is_some())
    }) {
        return None;
    }
    const FRAGMENT: &str = "__ripr_bound_fragment";
    if arm.transcriber.contains(FRAGMENT) || !arm.transcriber.trim().starts_with('{') {
        return None;
    }
    let expanded = substitute_fragments(&arm.transcriber, &names, &vec![FRAGMENT; names.len()])?;
    let parse = parse_clean_source_file(&format!("fn wrapped() {expanded}"))?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let mut block = function.body()?;
    if block
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    while block.statements().next().is_none() {
        let Some(ast::Expr::BlockExpr(inner)) = block.tail_expr() else {
            break;
        };
        if inner.modifier().is_some() || inner.label().is_some() {
            return None;
        }
        block = inner;
    }
    let statements: Vec<_> = block
        .statements()
        .map(|stmt| stmt.syntax().clone())
        .chain(block.tail_expr().map(|expr| expr.syntax().clone()))
        .collect();
    let (last, declarations) = statements.split_last()?;
    let mut locals = BTreeSet::new();
    for declaration in declarations {
        let binding = ast::LetStmt::cast(declaration.clone())?;
        let ast::Pat::IdentPat(pat) = binding.pat()? else {
            return None;
        };
        let name = pat.name()?.text().to_string();
        if pat.syntax().text() != name.as_str()
            || binding.let_else().is_some()
            || binding.initializer()?.syntax().text() != FRAGMENT
            || !locals.insert(name)
        {
            return None;
        }
    }
    if locals.is_empty() {
        return None;
    }
    let call = if let Some(stmt) = ast::ExprStmt::cast(last.clone()) {
        let ast::Expr::MacroExpr(expr) = stmt.expr()? else {
            return None;
        };
        expr.macro_call()?
    } else if let Some(expr) = ast::MacroExpr::cast(last.clone()) {
        expr.macro_call()?
    } else {
        ast::MacroCall::cast(last.clone())?
    };
    let name = call.path()?.as_single_name_ref()?.text().to_string();
    if !matches!(name.as_str(), "assert" | "assert_eq" | "assert_ne") {
        return None;
    }
    let (_, operands) = leading_operands(&call.syntax().text().to_string())?;
    operands
        .iter()
        .filter_map(|text| operand(text))
        .any(|expr| {
            let reads =
                |expr: &ast::Expr| bare_path(expr).is_some_and(|word| locals.contains(&word));
            reads(&expr)
                || matches!(expr, ast::Expr::CallExpr(call) if call.arg_list()
            .is_some_and(|args| args.args().any(|arg| reads(&arg))))
        })
        .then_some(name)
}

fn bare_path(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

fn operand(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("fn operand() {{ let value = {text}; }}"))?;
    let body = parse
        .tree()
        .syntax()
        .children()
        .find_map(ast::Fn::cast)?
        .body()?;
    let mut statements = body.statements();
    let ast::Stmt::LetStmt(binding) = statements.next()? else {
        return None;
    };
    if statements.next().is_some() || body.tail_expr().is_some() {
        return None;
    }
    binding.initializer()
}
