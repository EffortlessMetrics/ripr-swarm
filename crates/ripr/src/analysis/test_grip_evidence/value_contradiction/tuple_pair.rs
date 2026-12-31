//! The one element pair a tuple comparison decides (#19988, RIPR-SPEC-0197).
//! `assert_eq!((0u32, owner(2)), (0u32, 4))` holds exactly when
//! `owner(2) == 4` does: the owner-return pin reads that element as the bare
//! call, so every reading that holds the bare pin back has to see the same
//! pair, or a tuple earns a credit its own element does not.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasArgList, ast::HasName};

/// `left` and `right` narrowed to the element that decides their equality.
///
/// Two tuples of one arity narrow when every other position holds constant
/// text on both sides. With `through_name`, a tuple compared with a plain
/// name (a table row's expected tuple) narrows to its one open element and
/// keeps the name, whose value no reader can then take for the element's.
/// `None` for every other shape, which keeps the operands as written.
pub(super) fn deciding_element(
    left: &str,
    right: &str,
    through_name: bool,
) -> Option<(String, String)> {
    let is_tuple = |text: &str| text.trim_start().starts_with('(');
    if !is_tuple(left) && !is_tuple(right) {
        return None;
    }
    match (tuple_elements(left), tuple_elements(right)) {
        (Some(left), Some(right)) if left.len() == right.len() => {
            let mut open = left
                .into_iter()
                .zip(right)
                .filter(|(left, right)| !(left.constant && right.constant));
            let (Some((left, right)), None) = (open.next(), open.next()) else {
                return None;
            };
            Some((left.text, right.text))
        }
        (Some(elements), None) if through_name && is_name(right) => {
            Some((sole_open_element(elements)?, right.to_string()))
        }
        (None, Some(elements)) if through_name && is_name(left) => {
            Some((left.to_string(), sole_open_element(elements)?))
        }
        _ => None,
    }
}

struct Element {
    text: String,
    /// The element is a literal, a path or an operator form of those, so
    /// evaluating it calls nothing.
    constant: bool,
}

fn sole_open_element(elements: Vec<Element>) -> Option<String> {
    let mut open = elements.into_iter().filter(|element| !element.constant);
    match (open.next(), open.next()) {
        (Some(element), None) => Some(element.text),
        _ => None,
    }
}

fn is_name(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn tuple_elements(operand: &str) -> Option<Vec<Element>> {
    if !operand.trim_start().starts_with('(') {
        return None;
    }
    let parse = parse_clean_source_file_memoized(&format!("const RIPR: () = {};", operand.trim()))?;
    let item = parse
        .tree()
        .syntax()
        .children()
        .find_map(ast::Const::cast)
        .filter(|item| item.name().is_some())?;
    let ast::Expr::TupleExpr(tuple) = item.body()? else {
        return None;
    };
    let elements: Vec<Element> = tuple
        .fields()
        .map(|field| Element {
            text: field.syntax().text().to_string(),
            constant: is_constant(&field),
        })
        .collect();
    (elements.len() >= 2).then_some(elements)
}

fn is_constant(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::PrefixExpr(prefix) => prefix.expr().is_some_and(|inner| is_constant(&inner)),
        ast::Expr::ParenExpr(paren) => paren.expr().is_some_and(|inner| is_constant(&inner)),
        ast::Expr::RefExpr(reference) => reference.expr().is_some_and(|inner| is_constant(&inner)),
        // The pin reads `String::from("text")` as the literal it holds.
        ast::Expr::CallExpr(call) => {
            call.expr()
                .is_some_and(|callee| callee.syntax().text() == "String::from")
                && call.arg_list().is_some_and(|arguments| {
                    arguments
                        .args()
                        .all(|argument| matches!(argument, ast::Expr::Literal(_)))
                })
        }
        _ => false,
    }
}
