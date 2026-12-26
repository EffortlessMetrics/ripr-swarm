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
    if !assertion.contains("format") {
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
    let path = call.path()?.syntax().text().to_string();
    if !matches!(
        path.trim_start_matches("::"),
        "format" | "std::format" | "alloc::format"
    ) {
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
        // `format!("{text}", text = s)`
        [value] => value
            .strip_prefix(placeholder)?
            .trim_start()
            .strip_prefix('=')
            .filter(|value| !value.starts_with('='))
            .map(|value| value.trim().to_string()),
        [] if !placeholder.is_empty() => Some(placeholder.to_string()),
        _ => None,
    }
}

/// One call of a test that borrows the buffer mutably.
pub(super) struct Loan<'a> {
    /// The called function's own name.
    pub(super) callee: &'a str,
    /// `Log` in `Log::put(..)`.
    pub(super) qualifier: Option<&'a str>,
    /// The place of the buffer among the written arguments.
    pub(super) position: usize,
}

/// Whether `value` is a local `String` of the test that one of its calls
/// passes as `&mut` to a function `writes` accepts.
pub(super) fn is_written_buffer(
    test_body: &str,
    value: &str,
    writes: impl Fn(Loan<'_>) -> bool,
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
                .any(|root| lends_to(&root, &[&format!("&mut {name}")], &writes)))
        .then_some(())
    };
    read().is_some()
}

/// Whether the function `definition` hands its parameter `name` on as it is
/// to a call `writes` accepts. A parameter that only goes through another
/// local is not followed.
pub(super) fn hands_on_parameter(
    definition: &str,
    name: &str,
    writes: impl Fn(Loan<'_>) -> bool,
) -> bool {
    parse_clean_source_file_memoized(definition).is_some_and(|parse| {
        let spellings = [name, &format!("&mut *{name}"), &format!("&mut {name}")];
        lends_to(parse.tree().syntax(), &spellings, &writes)
    })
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

/// Whether a call below `root` that `writes` accepts takes an argument with
/// one of the given spellings.
fn lends_to(root: &SyntaxNode, spellings: &[&str], writes: &impl Fn(Loan<'_>) -> bool) -> bool {
    let is_loan = |argument: &ast::Expr| {
        let written = argument.syntax().text().to_string();
        let words = written.split_whitespace().collect::<Vec<_>>().join(" ");
        spellings.contains(&words.as_str())
    };
    let accepted = |node: SyntaxNode| {
        let (callee, qualifier, arguments) = match ast::MethodCallExpr::cast(node.clone()) {
            Some(call) => (call.name_ref()?, None, call.arg_list()?),
            None => {
                let call = ast::CallExpr::cast(node)?;
                let ast::Expr::PathExpr(path) = call.expr()? else {
                    return None;
                };
                let path = path.path()?;
                let qualifier = path
                    .qualifier()
                    .and_then(|path| path.segment()?.name_ref())
                    .map(|name| name.text().to_string());
                (path.segment()?.name_ref()?, qualifier, call.arg_list()?)
            }
        };
        let position = arguments.args().position(|argument| is_loan(&argument))?;
        writes(Loan {
            callee: callee.text().trim_start_matches("r#"),
            qualifier: qualifier.as_deref(),
            position,
        })
        .then_some(())
    };
    root.descendants().any(|node| accepted(node).is_some())
}

/// Methods that turn a value into a plain one of another type.
const PLAIN_RESULTS: &[&str] = &[
    "capacity",
    "cmp",
    "count",
    "eq",
    "is_empty",
    "len",
    "ne",
    "partial_cmp",
    "to_string",
];

/// Whether `value` names one of `types` (a type, an alias or a constant of
/// one), itself or through the one `let` that binds it. `returns_another`
/// tells whether a function of the workspace returns some other type.
pub(super) fn is_value_of(
    test_body: &str,
    value: &str,
    types: &[String],
    returns_another: impl Fn(&str) -> bool,
) -> bool {
    let names_one = |text: &str| types.iter().any(|ty| contains_as_whole_word(text, ty));
    // `Version::parse("7").len()`, `Version::parse("7").major` and
    // `major_of(&Version::parse("7"))` name the type and hold a value of
    // another one.
    let is_part = |expr: &ast::Expr| match expr {
        ast::Expr::FieldExpr(_) => true,
        ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| {
            PLAIN_RESULTS.contains(&name.text().trim()) || returns_another(name.text().trim())
        }),
        ast::Expr::CallExpr(call) => matches!(call.expr(), Some(ast::Expr::PathExpr(path))
            if path
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .is_some_and(|name| returns_another(name.text().trim()))),
        _ => false,
    };
    if names_one(value) {
        let mut expr = parse_expression(value.trim());
        while let Some(ast::Expr::RefExpr(reference)) = &expr {
            expr = reference.expr();
        }
        return expr.is_some_and(|expr| !is_part(&expr));
    }
    let name = value.trim_start_matches('&').trim();
    let read = || {
        let parse = parse_clean_source_file_memoized(test_body)?;
        let body = parse.tree().syntax().clone();
        let initializer = sole_initializer(&body, name)?;
        let binding = initializer.syntax().parent()?;
        let annotated = ast::LetStmt::cast(binding.clone())?
            .ty()
            .is_some_and(|ty| names_one(&ty.syntax().text().to_string()));
        if annotated {
            return Some(());
        }
        (!is_part(&initializer) && names_one(&initializer.syntax().text().to_string()))
            .then_some(())
    };
    read().is_some()
}

#[cfg(test)]
mod tests;
