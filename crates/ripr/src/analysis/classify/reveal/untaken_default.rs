//! #21142: a changed `unwrap_or` default that the asserted value shows was not taken.
//!
//! `timeout: self.timeout.unwrap_or(3_000)` changes only the default. A test
//! that reads `.timeout` and expects `500` passed on the old version, where the
//! default was another number, so its input holds a value and both versions
//! return it. The assertion names the changed field but cannot fail.

use super::assertion_comparison_operands;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::Probe;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

#[derive(Debug, PartialEq, Eq)]
enum Literal {
    Integer(u128),
    Text(String),
    Char(char),
    Bool(bool),
}

/// The one struct field whose `unwrap_or` default the change edits.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChangedDefault {
    field: String,
    old: Literal,
    new: Literal,
}

impl ChangedDefault {
    /// `None` unless one field's default literal is the whole difference.
    pub(super) fn read(probe: &Probe) -> Option<Self> {
        let before = probe.before.as_deref()?;
        // Read for every probe, so the text answers first.
        if !before.contains("unwrap_or") || !probe.expression.contains("unwrap_or") {
            return None;
        }
        let old = record_fields(before)?;
        let new = record_fields(&probe.expression)?;
        if old.len() != new.len() {
            return None;
        }
        let mut changed = old
            .iter()
            .zip(&new)
            .filter(|(old, new)| old.syntax().text() != new.syntax().text());
        let (old, new) = changed.next()?;
        if changed.next().is_some() {
            return None;
        }
        let field = new.field_name()?.text().to_string();
        if old.field_name()?.text() != field {
            return None;
        }
        let (old_value, old_default) = defaulted(old)?;
        let (new_value, new_default) = defaulted(new)?;
        (old_value == new_value).then_some(Self {
            field,
            old: old_default,
            new: new_default,
        })
    }

    /// Whether `assertion` compares the field with a literal that neither
    /// version uses as the default, or with a value that `test_body` itself
    /// puts into the field.
    pub(super) fn is_not_taken_in(&self, assertion: &str, test_body: &str) -> bool {
        if !assertion.trim_start().contains("assert_eq!") {
            return false;
        }
        let Some([left, right]) = assertion_comparison_operands(assertion) else {
            return false;
        };
        let expects_another = |read: &str, expected: &str| {
            reads_field(read, &self.field)
                && (literal(expected)
                    .is_some_and(|expected| expected != self.old && expected != self.new)
                    || writes_field(test_body, &self.field, expected))
        };
        expects_another(left, right) || expects_another(right, left)
    }
}

/// The fields of the struct literal `text` is, or of the one `field: value,`
/// line it is.
fn record_fields(text: &str) -> Option<Vec<ast::RecordExprField>> {
    let text = text.trim();
    // The changed line is the whole literal, or one field line of it.
    [
        format!("fn probe() {{ {text}\n }}"),
        format!("fn probe() {{ Probe {{ {text}\n }} }}"),
    ]
    .iter()
    .find_map(|source| {
        let parse = parse_clean_source_file_memoized(source)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let ast::Expr::RecordExpr(record) = function.body()?.stmt_list()?.tail_expr()? else {
            return None;
        };
        Some(record.record_expr_field_list()?.fields().collect())
    })
}

/// `value` and `K` of a field written `value.unwrap_or(K)`.
fn defaulted(field: &ast::RecordExprField) -> Option<(String, Literal)> {
    let ast::Expr::MethodCallExpr(call) = field.expr()? else {
        return None;
    };
    if call.name_ref()?.text() != "unwrap_or" {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let default = literal(&arguments.next()?.syntax().text().to_string())?;
    Some((call.receiver()?.syntax().text().to_string(), default))
}

/// Whether `operand` is a read of `.field` and nothing more.
fn reads_field(operand: &str, field: &str) -> bool {
    matches!(expression(operand), Some(ast::Expr::FieldExpr(read))
        if read.name_ref().is_some_and(|name| name.text() == field))
}

/// Whether `body` writes `value`, a literal or a name, as the input of `field`:
/// `field: Some(value)`, `field: value`, `.with_field(value)` or a bare
/// `Some(value)`. Macro arguments, so other assertions, are not read.
fn writes_field(body: &str, field: &str, value: &str) -> bool {
    let Some(value) = expression(value) else {
        return false;
    };
    let name = match &value {
        ast::Expr::PathExpr(path) => Some(path.syntax().text().to_string()),
        ast::Expr::Literal(_) => None,
        _ => return false,
    };
    let value = literal_of(&value);
    if name.is_none() && value.is_none() {
        return false;
    }
    let is_value = |written: &ast::Expr| match written {
        ast::Expr::PathExpr(path) => {
            name.is_some() && name.as_deref() == Some(path.syntax().text().to_string().as_str())
        }
        ast::Expr::Literal(_) => value.is_some() && literal_of(written) == value,
        _ => false,
    };
    // The body is a whole function or its statements.
    [body.to_string(), format!("fn probe() {{ {body}\n }}")]
        .iter()
        .find_map(|source| parse_clean_source_file_memoized(source))
        .is_some_and(|parse| {
            parse.tree().syntax().descendants().any(|node| {
                if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                    return call
                        .name_ref()
                        .is_some_and(|name| name.text().contains(field))
                        && call
                            .arg_list()
                            .is_some_and(|list| list.args().any(|written| is_value(&written)));
                }
                if let Some(call) = ast::CallExpr::cast(node.clone()) {
                    return call
                        .expr()
                        .is_some_and(|callee| callee.syntax().text() == "Some")
                        && call
                            .arg_list()
                            .is_some_and(|list| list.args().any(|written| is_value(&written)));
                }
                ast::RecordExprField::cast(node).is_some_and(|written| {
                    written
                        .field_name()
                        .is_some_and(|name| name.text() == field)
                        && written.expr().is_some_and(|written| is_value(&written))
                })
            })
        })
}

fn literal(text: &str) -> Option<Literal> {
    literal_of(&expression(text)?)
}

fn literal_of(value: &ast::Expr) -> Option<Literal> {
    let ast::Expr::Literal(literal) = value else {
        return None;
    };
    match literal.kind() {
        ast::LiteralKind::IntNumber(number) => {
            // `5f64` is a float.
            if number
                .suffix()
                .is_some_and(|suffix| suffix.starts_with('f'))
            {
                return None;
            }
            number.value().ok().map(Literal::Integer)
        }
        ast::LiteralKind::String(text) => Some(Literal::Text(text.value().ok()?.into_owned())),
        ast::LiteralKind::Char(value) => value.value().ok().map(Literal::Char),
        ast::LiteralKind::Bool(value) => Some(Literal::Bool(value)),
        _ => None,
    }
}

fn expression(text: &str) -> Option<ast::Expr> {
    parse_clean_source_file_memoized(&format!("fn probe() {{ {}\n }}", text.trim()))?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?
        .tail_expr()
}
