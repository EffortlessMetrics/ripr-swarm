//! An assertion on the length of a returned text whose change keeps the
//! length (#23087): `format!("item {n}")` became `format!("item-{n}")` and
//! the test compares `label(1).len()`. Both versions pass it.

use super::owner_value_sink::parse_expression;
use super::reveal::{called_names, equality_operands};
use crate::analysis::extract::mask_comments_and_strings;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, AstToken, SyntaxNode,
    ast::{self, HasArgList},
};

/// Whether the equality `text` reads only the length of the text `owner`
/// returns, and the old and new text are equally long.
/// `value` is the value of a name the test binds once.
pub(in crate::analysis) fn compares_an_unmoved_length(
    probe: &Probe,
    owner: &str,
    text: &str,
    value: &dyn Fn(&str) -> Option<String>,
) -> bool {
    probe.family == ProbeFamily::ReturnValue
        // Most assertions read no length; do not parse the change for them.
        && ["len", "is_empty", "count"]
            .iter()
            .any(|read| super::reveal::contains_as_whole_word(text, read))
        && probe
            .before
            .as_deref()
            .is_some_and(|before| texts_are_equally_long(before, &probe.expression))
        && equality_operands(text).is_some_and(|[left, right]| {
            let calls = |operand: &str| called_names(operand).iter().any(|name| name == owner);
            [(&left, &right), (&right, &left)]
                .into_iter()
                .any(|(measured, other)| {
                    !calls(other)
                        && measured_value(measured).is_some_and(|measured| {
                            let holds = value(&measured);
                            is_call_of(holds.as_deref().unwrap_or(&measured), owner)
                                && (holds.is_none() || !names(other, &measured))
                        })
                })
        })
}

/// What `operand` takes the length of.
fn measured_value(operand: &str) -> Option<String> {
    let ast::Expr::MethodCallExpr(read) = parse_expression(operand)? else {
        return None;
    };
    if read.arg_list()?.args().next().is_some() {
        return None;
    }
    let measured = match read.name_ref()?.text() {
        "len" | "is_empty" => read.receiver()?,
        "count" => {
            let ast::Expr::MethodCallExpr(parts) = read.receiver()? else {
                return None;
            };
            matches!(parts.name_ref()?.text(), "chars" | "bytes").then(|| parts.receiver())??
        }
        _ => return None,
    };
    Some(measured.syntax().text().to_string())
}

fn is_call_of(value: &str, owner: &str) -> bool {
    match parse_expression(value) {
        Some(ast::Expr::CallExpr(call)) => matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
            if callee
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .is_some_and(|name| name.text() == owner)),
        Some(ast::Expr::MethodCallExpr(call)) => {
            call.name_ref().is_some_and(|name| name.text() == owner)
        }
        _ => false,
    }
}

fn names(text: &str, name: &str) -> bool {
    super::reveal::contains_as_whole_word(&mask_comments_and_strings(text), name)
}

/// Whether `before` and `after` are one text each and differ only in string
/// contents of the same length around the same placeholders.
fn texts_are_equally_long(before: &str, after: &str) -> bool {
    let shape = |text: &str| {
        let expression = parse_expression(text)?;
        builds_one_text(&expression)?;
        shape_of(expression.syntax())
    };
    before != after
        && shape(before)
            .zip(shape(after))
            .is_some_and(|(before, after)| before == after)
}

/// A string literal, one converted to a `String`, or a `format!`.
fn builds_one_text(expression: &ast::Expr) -> Option<()> {
    let is_text = |expression: &ast::Expr| {
        matches!(expression, ast::Expr::Literal(literal)
            if matches!(literal.kind(), ast::LiteralKind::String(_)))
    };
    let accepted = match expression {
        ast::Expr::MacroExpr(call) => call.macro_call()?.path()?.syntax().text() == "format",
        ast::Expr::MethodCallExpr(call) => {
            is_text(&call.receiver()?)
                && matches!(call.name_ref()?.text(), "to_string" | "to_owned" | "into")
        }
        ast::Expr::CallExpr(call) => {
            call.expr()?.syntax().text() == "String::from"
                && is_text(&call.arg_list()?.args().next()?)
        }
        expression => is_text(expression),
    };
    accepted.then_some(())
}

/// The tokens of `node`, with the plain text of each string replaced by its
/// length. `None` when a string is not plain: a raw one, an escape.
fn shape_of(node: &SyntaxNode) -> Option<Vec<String>> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| {
            if ast::String::can_cast(token.kind()) {
                let text = token.text();
                let plain = text.strip_prefix('"')?.strip_suffix('"')?;
                (plain.is_ascii() && !plain.contains('\\')).then(|| text_shape(plain))
            } else {
                Some(token.text().to_string())
            }
        })
        .collect()
}

fn text_shape(text: &str) -> String {
    let mut inside = false;
    text.chars()
        .map(|character| {
            inside = (inside || character == '{') && character != '}';
            if inside || character == '}' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
