//! #20707: an assertion on the whole text of one value, `format!("{}", v)` or
//! `format!("{v}")` with nothing else in the format string.
//!
//! The `{}` says nothing about the object behind it: `Display` may print one
//! field only. The text does show the changed effect when the value is the
//! buffer the owner wrote into, or when its type's `Display` runs the owner.

use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reveal::{assertion_comparison_operands, contains_as_whole_word};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasArgList, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

/// The value whose whole text the assertion compares, as written.
pub(super) fn rendered_value(assertion: &str) -> Option<String> {
    if !assertion.contains("format!") {
        return None;
    }
    let mut values = assertion_comparison_operands(assertion)?
        .into_iter()
        .filter_map(rendered_operand);
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn rendered_operand(operand: &str) -> Option<String> {
    let mut expr = parse_expression(operand.trim())?;
    while let ast::Expr::RefExpr(reference) = &expr {
        expr = reference.expr()?;
    }
    let ast::Expr::MacroExpr(call) = expr else {
        return None;
    };
    let call = call.macro_call()?;
    if call.path()?.syntax().text() != "format" {
        return None;
    }
    let arguments = macro_arguments(&call)?;
    let (format, values) = arguments.split_first()?;
    let placeholder = format
        .strip_prefix("\"{")?
        .strip_suffix("}\"")
        .filter(|name| name.chars().all(|ch| ch == '_' || ch.is_alphanumeric()))?;
    match values {
        [value] if placeholder.is_empty() || placeholder == "0" => Some(value.clone()),
        [] if !placeholder.is_empty() => Some(placeholder.to_string()),
        _ => None,
    }
}

/// Whether `value` is a local `String` of the test that one of its calls
/// passes as `&mut` to the owner or to a function `reaches_owner` names.
pub(super) fn is_written_buffer(
    test_body: &str,
    value: &str,
    reaches_owner: impl Fn(&str) -> bool,
) -> bool {
    let name = value.trim_start_matches('&').trim();
    let read = || {
        let parse = parse_clean_source_file_memoized(test_body)?;
        let body = parse.tree().syntax().clone();
        let initializer = sole_initializer(&body, name)?;
        let text = initializer.syntax().text().to_string();
        let is_string = text.starts_with("String::")
            || text.starts_with('"')
                && (text.ends_with(".to_string()") || text.ends_with(".to_owned()"));
        let in_macros = body
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter_map(|call| macro_arguments(&call))
            .flatten()
            .filter_map(|argument| parse_expression(&argument))
            .map(|argument| argument.syntax().clone());
        (is_string
            && std::iter::once(body.clone())
                .chain(in_macros)
                .any(|root| lends_to(&root, name, &reaches_owner)))
        .then_some(())
    };
    read().is_some()
}

/// The initializer of the one binding of `name`.
fn sole_initializer(body: &SyntaxNode, name: &str) -> Option<ast::Expr> {
    let mut bindings = body
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
    let (pattern, None) = (bindings.next()?, bindings.next()) else {
        return None;
    };
    ast::LetStmt::cast(pattern.syntax().parent()?)?.initializer()
}

fn lends_to(root: &SyntaxNode, name: &str, reaches_owner: &impl Fn(&str) -> bool) -> bool {
    root.descendants().any(|node| {
        let (callee, arguments) = if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            (call.name_ref(), call.arg_list())
        } else if let Some(call) = ast::CallExpr::cast(node) {
            let callee = match call.expr() {
                Some(ast::Expr::PathExpr(path)) => path
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref()),
                _ => None,
            };
            (callee, call.arg_list())
        } else {
            return false;
        };
        callee.is_some_and(|callee| reaches_owner(callee.text().trim_start_matches("r#")))
            && arguments.is_some_and(|arguments| {
                arguments.args().any(|argument| {
                    matches!(argument, ast::Expr::RefExpr(reference)
                        if reference.mut_token().is_some()
                            && reference
                                .expr()
                                .is_some_and(|lent| lent.syntax().text() == name))
                })
            })
    })
}

/// Whether `value` names one of `types` (a type, an alias or a constant of
/// one), itself or through the one `let` that binds it.
pub(super) fn is_value_of(test_body: &str, value: &str, types: &[String]) -> bool {
    let names_one = |text: &str| types.iter().any(|ty| contains_as_whole_word(text, ty));
    if names_one(value) {
        return true;
    }
    let name = value.trim_start_matches('&').trim();
    let read = || {
        let parse = parse_clean_source_file_memoized(test_body)?;
        let body = parse.tree().syntax().clone();
        let binding = sole_initializer(&body, name)?.syntax().parent()?;
        names_one(&binding.text().to_string()).then_some(())
    };
    read().is_some()
}

#[cfg(test)]
mod tests;
