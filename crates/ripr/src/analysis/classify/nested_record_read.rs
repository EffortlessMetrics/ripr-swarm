//! #17154: a changed field whose new initializer is itself a record literal.
//!
//! `Outer { inner: Inner { x: dx, lift: 1 }, k: 2 }` changes `inner` only
//! through its `lift`. A test that reads `p.inner.x` shares the field name
//! `inner` with the change, yet `x` holds the same value on both versions,
//! so the read observes nothing the diff moved. The token route credited
//! the shared name as observation.
//!
//! This module names such a nested field, the sub-fields the diff changed
//! in it, and the tokens that name only its unchanged part. An assertion
//! whose compared operands reach that field only through reads of unchanged
//! sub-fields gives up those tokens; every other use of the field (compared
//! whole, a method call on it, a read of a changed sub-field, a bare binding
//! of the same name) keeps today's reading. Static evidence only: it narrows
//! credit, it never adds any.

use super::super::rust_index::extract_identifier_tokens;
use super::builder_override::{changed_struct_literal_fields, struct_literal_field_texts};
use super::owner_value_sink::{macro_arguments, parse_expression};
use crate::analysis::extract::assertion_oracle_text;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{AstNode, ast};

/// One changed field of the owner's constructed record whose initializer is
/// a record literal.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct NestedRecordField {
    /// The outer field (`inner`).
    pub(super) field: String,
    /// The nested literal's sub-fields the diff changed (`lift`). Empty when
    /// the old text does not show them: then every sub-field read is past.
    pub(super) changed: Vec<String>,
    /// Tokens that name only the field and its unchanged sub-fields: the
    /// field name, unchanged sub-field names and identifiers of their
    /// initializers that no changed sub-field's text also names.
    pub(super) past_tokens: Vec<String>,
}

/// The nested record fields `probe` changes: for `field_construction`, the
/// constructed field when its initializer is a record literal; for
/// `return_value` on a struct literal, each field whose initializer changed
/// and is a record literal.
pub(super) fn nested_record_fields(probe: &Probe) -> Vec<NestedRecordField> {
    nested_fields_of(&probe.family, probe.before.as_deref(), &probe.expression)
}

fn nested_fields_of(
    family: &ProbeFamily,
    before: Option<&str>,
    expression: &str,
) -> Vec<NestedRecordField> {
    match family {
        ProbeFamily::FieldConstruction => {
            let Some((field, after)) = field_initializer(expression) else {
                return Vec::new();
            };
            let before = before
                .and_then(field_initializer)
                .filter(|(name, _)| *name == field)
                .map(|(_, text)| text);
            nested_field(field, before, after).into_iter().collect()
        }
        ProbeFamily::ReturnValue => {
            let Some(before) = before else {
                return Vec::new();
            };
            let before = struct_literal_field_texts(before);
            struct_literal_field_texts(expression)
                .iter()
                .filter_map(|(name, after)| {
                    let old = before
                        .iter()
                        .find(|(old, _)| old == name)
                        .map(|(_, text)| text.as_str());
                    if old.is_some_and(|old| old.trim() == after.trim()) {
                        return None;
                    }
                    nested_field(name, old, after)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// `field: initializer` split at its single `:`, trailing comma dropped.
fn field_initializer(expression: &str) -> Option<(&str, &str)> {
    let expression = expression.trim().trim_end_matches(',').trim();
    let colon = expression.find(':')?;
    let rest = &expression[colon + 1..];
    if rest.starts_with(':') {
        return None;
    }
    let field = expression[..colon].trim();
    let plain = !field.is_empty()
        && field
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && !field.starts_with(|first: char| first.is_ascii_digit());
    plain.then_some((field, rest.trim()))
}

fn nested_field(field: &str, before: Option<&str>, after: &str) -> Option<NestedRecordField> {
    let after_fields = struct_literal_field_texts(after);
    if after_fields.is_empty() {
        return None;
    }
    let changed: Vec<String> = match before {
        Some(before) => changed_struct_literal_fields(before, after).unwrap_or_else(|| {
            // Every field changed, or a `..base` spread: compare the
            // initializers the two literals share by name. A field the old
            // literal does not name counts as changed.
            let before_fields = struct_literal_field_texts(before);
            after_fields
                .iter()
                .filter(|(name, text)| {
                    !before_fields
                        .iter()
                        .any(|(old, old_text)| old == name && old_text.trim() == text.trim())
                })
                .map(|(name, _)| name.clone())
                .collect()
        }),
        None => Vec::new(),
    };
    let changed_tokens: Vec<String> = after_fields
        .iter()
        .filter(|(name, _)| changed.contains(name))
        .flat_map(|(name, text)| extract_identifier_tokens(&format!("{name} {text}")))
        .collect();
    let mut past_tokens: Vec<String> = extract_identifier_tokens(field);
    past_tokens.extend(
        after_fields
            .iter()
            .filter(|(name, _)| !changed.contains(name))
            .flat_map(|(name, text)| extract_identifier_tokens(&format!("{name} {text}"))),
    );
    past_tokens.retain(|token| !changed_tokens.contains(token));
    past_tokens.sort();
    past_tokens.dedup();
    Some(NestedRecordField {
        field: field.to_string(),
        changed,
        past_tokens,
    })
}

/// Whether the compared operands of `assertion_text` name `nested.field`
/// at least once, and only as a field read followed by a read of a sub-field
/// the diff did not change (`p.inner.x`). Any other mention of the name
/// (compared whole, a method call, a changed sub-field, a bare binding) or
/// operands that do not parse answer `false`, which keeps the token reading.
pub(super) fn reads_only_past(assertion_text: &str, nested: &NestedRecordField) -> bool {
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&operands) else {
        return false;
    };
    let Some(arguments) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return false;
    };
    let mut past = 0usize;
    for argument in &arguments {
        let Some(expr) = parse_expression(argument) else {
            return false;
        };
        for name in expr.syntax().descendants().filter_map(ast::NameRef::cast) {
            if name.text() != nested.field.as_str() {
                continue;
            }
            if !reads_past(&name, nested) {
                return false;
            }
            past += 1;
        }
    }
    past > 0
}

/// `name` is the field of a field read whose result is itself read through
/// an unchanged sub-field.
fn reads_past(name: &ast::NameRef, nested: &NestedRecordField) -> bool {
    let Some(read) = name.syntax().parent().and_then(ast::FieldExpr::cast) else {
        return false;
    };
    let Some(outer) = read.syntax().parent().and_then(ast::FieldExpr::cast) else {
        return false;
    };
    let selects_read = outer
        .expr()
        .is_some_and(|base| base.syntax() == read.syntax());
    let sub = outer.name_ref().map(|sub| sub.text().to_string());
    selects_read && sub.is_some_and(|sub| !nested.changed.contains(&sub))
}

#[cfg(test)]
mod tests;
