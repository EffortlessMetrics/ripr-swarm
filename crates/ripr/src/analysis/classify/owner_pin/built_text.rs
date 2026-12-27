//! #21724: an expected value written as `format!("item-{}", 1)`.
//!
//! `assert_eq!(label(1), format!("item-{}", 1))` compares the owner's result
//! with a text the test builds, as it does when a `let` holds that text. The
//! operand is read in one closed form: a plain template whose arguments are
//! literals or names, plain or borrowed. Every name the template captures
//! (`{k}`) is written out as an argument, so the caller's gates see it. A
//! template that holds only literals is written as the text it makes, and the
//! caller compares that text with what both versions return.

use super::helper_arguments::string_contents;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

/// `operand` in the module's closed form, or `None`.
pub(super) fn written(operand: &str) -> Option<String> {
    let inner = operand
        .trim()
        .strip_prefix("format!")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    // Text chained after the macro leaves `inner` unbalanced.
    let parse =
        parse_clean_source_file_memoized(&format!("const RIPR: () = ripr_args({inner}\n);"))?;
    let ast::Expr::CallExpr(call) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Const::cast)?
        .body()?
    else {
        return None;
    };
    if call.expr()?.syntax().text() != "ripr_args" {
        return None;
    }
    let mut given = call.arg_list()?.args();
    let template = given.next()?.syntax().text().to_string();
    let mut given = given.map(|argument| argument_text(&argument));
    let mut arguments = Vec::new();
    // The template with each captured name taken out, and the finished text
    // while every argument so far is a literal.
    let (mut open, mut made) = (String::new(), Some(String::new()));
    let template = string_contents(&template)?;
    let mut rest = template.as_str();
    while let Some(ch) = rest.chars().next() {
        if let Some(tail) = rest.strip_prefix("{{").or_else(|| rest.strip_prefix("}}")) {
            open.extend([ch, ch]);
            made.iter_mut().for_each(|made| made.push(ch));
            rest = tail;
        } else if ch == '{' {
            let (hole, tail) = rest[1..].split_once('}')?;
            let (name, style) = hole.split_once(':').unwrap_or((hole, ""));
            // `{:>width$}` and `{:.*}` read more arguments.
            if style.contains(['$', '*', '{']) {
                return None;
            }
            let argument = if name.is_empty() {
                given.next()??
            } else if name.starts_with(|first: char| first.is_ascii_digit()) {
                return None;
            } else {
                name.to_string()
            };
            made = made
                .filter(|_| style.is_empty())
                .and_then(|made| Some(made + &shown(&argument)?));
            arguments.push(argument);
            open.push_str(&if style.is_empty() {
                "{}".to_string()
            } else {
                format!("{{:{style}}}")
            });
            rest = tail;
        } else if ch == '}' {
            return None;
        } else {
            open.push(ch);
            made.iter_mut().for_each(|made| made.push(ch));
            rest = &rest[ch.len_utf8()..];
        }
    }
    if given.next().is_some() {
        return None;
    }
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    Some(match made {
        Some(made) => quoted(&made),
        None => format!("format!({}, {})", quoted(&open), arguments.join(", ")),
    })
}

/// A literal, or a plain or borrowed name; `name = value` is not read.
fn argument_text(argument: &ast::Expr) -> Option<String> {
    let mut value = argument.clone();
    while let ast::Expr::RefExpr(borrowed) = &value {
        if borrowed.mut_token().is_some() {
            return None;
        }
        value = borrowed.expr()?;
    }
    let plain = match &value {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::PrefixExpr(negated) => {
            negated.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(negated.expr(), Some(ast::Expr::Literal(_)))
        }
        _ => false,
    };
    plain.then(|| value.syntax().text().to_string())
}

/// What `{}` prints for a literal, for the spellings that print as written.
fn shown(literal: &str) -> Option<String> {
    if matches!(literal, "true" | "false") {
        return Some(literal.to_string());
    }
    let digits = literal.strip_prefix('-').unwrap_or(literal);
    if digits == "0" || digits.starts_with(|first: char| ('1'..='9').contains(&first)) {
        let whole = digits.bytes().all(|byte| byte.is_ascii_digit());
        return (whole && literal != "-0").then(|| literal.to_string());
    }
    string_contents(literal)
}

#[cfg(test)]
mod tests;
