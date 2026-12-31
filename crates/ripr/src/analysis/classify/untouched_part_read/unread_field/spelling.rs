//! One text for every way to write the same value, so that a field whose text
//! alone changed does not count as changed (#22907).
//!
//! Two different values may share a text here. That only keeps the credit a
//! line has without the rule, so an unclear pair is read as the same value.

use ra_ap_syntax::{
    AstNode, NodeOrToken, SyntaxElement, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList},
};

/// Methods without arguments that hand on the receiver's value.
const SAME_VALUE_METHODS: [&str; 4] = ["clone", "into", "to_owned", "to_string"];

/// The value `code` writes, without spaces, comments, parentheses and
/// conversions, with number literals by value and the operands of `+` and `*`
/// in one order.
pub(super) fn spelling(code: &SyntaxNode) -> String {
    match ast::Expr::cast(code.clone()) {
        Some(ast::Expr::ParenExpr(inner)) => {
            if let Some(inner) = inner.expr() {
                return spelling(inner.syntax());
            }
        }
        Some(ast::Expr::Literal(literal)) => return literal_spelling(&literal),
        Some(ast::Expr::MethodCallExpr(call)) => {
            let hands_on = call
                .name_ref()
                .is_some_and(|name| SAME_VALUE_METHODS.contains(&&*name.text()))
                && call.arg_list().is_none_or(|list| list.args().count() == 0);
            if let Some(receiver) = call.receiver().filter(|_| hands_on) {
                return spelling(receiver.syntax());
            }
        }
        Some(ast::Expr::CallExpr(call)) => {
            let is_string_from = super::super::call_path(&call)
                .is_some_and(|path| path.syntax().text() == "String::from");
            let argument = call.arg_list().and_then(|list| list.args().next());
            if let Some(argument) = argument.filter(|_| is_string_from) {
                return spelling(argument.syntax());
            }
        }
        Some(ast::Expr::BinExpr(operation)) => {
            let operator = match operation.op_kind() {
                Some(ast::BinaryOp::ArithOp(ast::ArithOp::Add)) => Some("+"),
                Some(ast::BinaryOp::ArithOp(ast::ArithOp::Mul)) => Some("*"),
                _ => None,
            };
            if let (Some(operator), Some(left), Some(right)) =
                (operator, operation.lhs(), operation.rhs())
            {
                let mut sides = [spelling(left.syntax()), spelling(right.syntax())];
                sides.sort();
                return format!("({} {operator} {})", sides[0], sides[1]);
            }
        }
        _ => {}
    }
    let parts: Vec<_> = code.children_with_tokens().filter_map(part).collect();
    format!("({})", parts.join(" "))
}

fn part(element: SyntaxElement) -> Option<String> {
    match element {
        NodeOrToken::Node(node) => Some(spelling(&node)),
        NodeOrToken::Token(token) => (!token.kind().is_trivia()
            && token.kind() != SyntaxKind::COMMA)
            .then(|| token.text().to_string()),
    }
}

/// A number by its value and a plain text by its characters.
fn literal_spelling(literal: &ast::Literal) -> String {
    let value = match literal.kind() {
        ast::LiteralKind::IntNumber(number) => number.value().ok().map(|value| value.to_string()),
        ast::LiteralKind::FloatNumber(number) => number
            .split_into_parts()
            .0
            .replace('_', "")
            .parse::<f64>()
            .ok()
            .map(|value| format!("{value:?}")),
        ast::LiteralKind::String(text) => text.value().ok().map(|value| format!("{value:?}")),
        _ => None,
    };
    value.unwrap_or_else(|| literal.syntax().text().to_string())
}
