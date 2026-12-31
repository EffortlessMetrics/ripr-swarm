//! #20742: the payload of a changed error value.
//!
//! `matches!(actual, Err(E::Mismatch { .. }))` passes for any payload, so for
//! a change inside the payload (`E::Mismatch(a, b)` to `E::Mismatch(b, a)`)
//! that stub, once filled in, passes on the old and the new code. When the
//! changed expression builds the variant with values, the stub also asks for
//! those values:
//!
//! - when the test can write and compare the whole result,
//!   `assert_eq!(actual, Err(E::Mismatch(todo!(..), todo!(..))))`;
//! - otherwise the variant check stays, followed by a fill-in that says the
//!   payload is not checked yet.
//!
//! The changed code's payload expressions are quoted in the labels and never
//! written as expected values: the change may be the bug.

use super::super::syntax::parse_clean_source_file;
use super::{escape, one_line};
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasArgList};

/// The values the changed expression gives the variant.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Payload {
    /// `Err(E::V(a, b))`: the expressions, in order.
    Tuple(Vec<String>),
    /// `Err(E::V { name: a })`: the field names and expressions.
    Record(Vec<(String, String)>),
    /// The variant carries values, but the test cannot restate the whole
    /// result from this expression (`E::V { a, ..base }`, `.ok_or(E::V(a))`).
    Partial(String),
}

/// The payload `expression` gives `variant`, or `None` when it gives none or
/// builds the variant more than once.
pub(super) fn payload(expression: &str, variant: &str) -> Option<Payload> {
    let compact = |text: &str| text.split_whitespace().collect::<String>();
    let text = variant.trim();
    let text = text.strip_prefix("Err(").unwrap_or(text);
    let path = compact(text.split(['(', '{', ')']).next().unwrap_or_default());
    let statement = expression.trim().trim_end_matches([';', ',']);
    let parse = parse_clean_source_file(&format!("fn ripr() {{ {statement}; }}"))?;
    let mut found = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Expr::cast)
        .filter_map(|expr| {
            let payload = built_payload(&expr, &path, compact)?;
            Some(match payload {
                Payload::Partial(_) => payload,
                _ if is_whole_error(&expr) => payload,
                _ => Payload::Partial(one_line(&expr.syntax().text().to_string())),
            })
        });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The payload of `expr` when it is `path(..)` or `path { .. }` with values.
fn built_payload(
    expr: &ast::Expr,
    path: &str,
    compact: impl Fn(&str) -> String,
) -> Option<Payload> {
    let is_path = |text: String| compact(&text) == path;
    match expr {
        ast::Expr::CallExpr(call) if is_path(call.expr()?.syntax().text().to_string()) => {
            let values = call
                .arg_list()?
                .args()
                .map(|arg| one_line(&arg.syntax().text().to_string()))
                .collect::<Vec<_>>();
            (!values.is_empty()).then_some(Payload::Tuple(values))
        }
        ast::Expr::RecordExpr(record) if is_path(record.path()?.syntax().text().to_string()) => {
            let list = record.record_expr_field_list()?;
            let fields = list
                .fields()
                .map(|field| {
                    Some((
                        field.field_name()?.syntax().text().to_string(),
                        one_line(&field.expr()?.syntax().text().to_string()),
                    ))
                })
                .collect::<Option<Vec<_>>>();
            match fields {
                Some(fields) if list.dotdot_token().is_none() => {
                    (!fields.is_empty()).then_some(Payload::Record(fields))
                }
                _ => Some(Payload::Partial(one_line(
                    &record.syntax().text().to_string(),
                ))),
            }
        }
        _ => None,
    }
}

/// Whether `expr` is the whole argument of an `Err(..)` that nothing converts:
/// the statement is that `Err(..)`, optionally returned.
fn is_whole_error(expr: &ast::Expr) -> bool {
    let Some(call) = expr
        .syntax()
        .parent()
        .and_then(|list| list.parent())
        .and_then(ast::CallExpr::cast)
    else {
        return false;
    };
    let is_err = call
        .expr()
        .is_some_and(|callee| callee.syntax().text() == "Err");
    is_err
        && call.syntax().parent().is_some_and(|parent| {
            ast::ExprStmt::can_cast(parent.kind()) || ast::ReturnExpr::can_cast(parent.kind())
        })
}

impl Payload {
    /// `path` built with one labelled `todo!()` per value, and the labels;
    /// `None` when the whole value cannot be restated.
    pub(super) fn fill_in(&self, path: &str) -> Option<(String, Vec<String>)> {
        let todo = |label: &String| format!("todo!(\"{}\")", escape(label));
        match self {
            Payload::Tuple(values) => {
                let count = values.len();
                let labels = values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let position = match count {
                            1 => "the value".to_string(),
                            _ => format!("value {} of {count}", index + 1),
                        };
                        label(&position, path, value)
                    })
                    .collect::<Vec<_>>();
                let written = labels.iter().map(todo).collect::<Vec<_>>().join(", ");
                Some((format!("{path}({written})"), labels))
            }
            Payload::Record(fields) => {
                let labels = fields
                    .iter()
                    .map(|(name, value)| label(&format!("the field `{name}`"), path, value))
                    .collect::<Vec<_>>();
                let written = fields
                    .iter()
                    .zip(&labels)
                    .map(|((name, _), label)| format!("{name}: {}", todo(label)))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some((format!("{path} {{ {written} }}"), labels))
            }
            Payload::Partial(_) => None,
        }
    }

    /// The fill-in that follows a variant-only check.
    pub(super) fn unchecked_label(&self, path: &str) -> String {
        let changed = match self {
            Payload::Tuple(values) => values
                .iter()
                .map(|value| format!("`{value}`"))
                .collect::<Vec<_>>()
                .join(", "),
            Payload::Record(fields) => fields
                .iter()
                .map(|(name, value)| format!("`{name}: {value}`"))
                .collect::<Vec<_>>()
                .join(", "),
            Payload::Partial(text) => format!("`{text}`"),
        };
        format!(
            "ripr: the line above checks only the variant; assert the values `{path}` should carry too (the changed code writes {changed}), or delete this line if they are not part of the change"
        )
    }
}

fn label(what: &str, path: &str, changed: &str) -> String {
    format!(
        "ripr: write {what} `{path}` should carry (the changed code writes `{changed}`; keep the intended one)"
    )
}

#[cfg(test)]
mod tests;
