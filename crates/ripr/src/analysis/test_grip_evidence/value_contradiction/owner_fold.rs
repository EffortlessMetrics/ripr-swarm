//! One owner version read for the both-versions fold (#15272).
//!
//! The integer fold reads a free function of scalar result. Two more owner
//! shapes let a test pass identically on a changed owner and its base side:
//!
//! - a method reading its receiver's fields (`self.base * 3`), called on a
//!   record literal the test spells (`Acc { base: 0 }.double()`);
//! - a tuple tail (`(a, a >= 0)`), compared whole (`pair(5) == (5, true)`).
//!
//! Both are read by rewriting the owner text into free functions the scalar
//! fold already evaluates: `self.field` becomes a parameter, and a tuple tail
//! becomes one function per component. Nothing here evaluates anything new.
//!
//! Both readings support "the versions agree at this call" and "the versions
//! differ somewhere". Neither supports "this exact assertion separates them":
//! the callers leave a differing receiver call or tuple unread, so the
//! readings can withhold credit and cannot grant it.

use super::{
    Value, bool_payload_operand_range, fold_expression, fold_function_value_within, strip_parens,
};
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, TextRange,
    ast::{self, HasArgList, HasGenericArgs},
};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

/// What an owner returns at one call.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Folded {
    Scalar(Value),
    /// Each component of a tuple tail, in order.
    Tuple(Vec<Value>),
}

/// What every generated field parameter starts with. An owner that already
/// spells it is not read: its own name could take a field's place.
const FIELD_PARAMETER_PREFIX: &str = "ripr_receiver_field_";

/// The parameter a receiver field becomes in the free form.
fn field_parameter(field: &str) -> String {
    format!("{FIELD_PARAMETER_PREFIX}{field}")
}

/// A field name as the receiver map keys it: without a raw `r#` prefix, so
/// `self.r#type` and `Acc { r#type: 0 }` name one field and the generated
/// parameter is a plain identifier.
fn field_key(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// One owner version in free-function form.
pub(super) struct OwnerFold {
    /// The owner as a free function: its own text, or a method's text with
    /// the receiver replaced by one parameter per field it reads.
    text: String,
    /// The receiver fields the free form takes ahead of the owner's own
    /// parameters, sorted; `None` for an owner without a receiver.
    receiver_fields: Option<Vec<String>>,
    /// The owner's own parameter count, the receiver aside.
    parameters: usize,
    /// One free function per component of a tuple tail, read on first use,
    /// with the operand width a `bool` component's fold is held to.
    components: OnceCell<Option<Vec<TupleComponent>>>,
    /// The width every integer the fold produces must fit when the return
    /// type names none (a peeled `bool` payload, #16400); `None` otherwise.
    operand_range: Option<(i128, i128)>,
}

impl OwnerFold {
    /// `None` when the text is not one cleanly parsed function, or when a
    /// receiver is used as anything but the base of a plain field read.
    pub(super) fn read(body: &str) -> Option<Self> {
        // One owner is read once per changed line it holds; the memo keeps
        // its current text from being parsed again each time.
        let parse = parse_clean_source_file_memoized(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let param_list = function.param_list()?;
        let parameters = param_list.params().count();
        let Some(receiver) = param_list.self_param() else {
            return Some(Self {
                text: body.to_string(),
                receiver_fields: None,
                parameters,
                components: OnceCell::new(),
                operand_range: None,
            });
        };
        // `&mut self` and `mut self` may write a field before reading it, and
        // a typed receiver (`self: Box<Self>`) reads through another type.
        // A name of the owner's own that looks generated could shadow a
        // field's parameter.
        if receiver.mut_token().is_some()
            || receiver.ty().is_some()
            || body.contains(FIELD_PARAMETER_PREFIX)
        {
            return None;
        }
        let mut fields = BTreeSet::new();
        let mut edits: Vec<(TextRange, String)> = Vec::new();
        let receiver_range = receiver.syntax().text_range();
        for token in function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::SELF_KW)
        {
            if receiver_range.contains_range(token.text_range()) {
                continue;
            }
            // `self` must be the whole base of `self.name`: a bare `self`
            // (passed on, compared, returned), `self.0`, `self.method()` or a
            // `self` inside a macro's tokens is not a field value.
            let path_expr = token.parent_ancestors().find_map(ast::PathExpr::cast)?;
            if path_expr.syntax().text_range() != token.text_range() {
                return None;
            }
            let field = path_expr.syntax().parent().and_then(ast::FieldExpr::cast)?;
            let name = field.name_ref()?;
            if name.syntax().text().to_string().parse::<u64>().is_ok() {
                return None;
            }
            let name = field_key(&name.syntax().text().to_string()).to_string();
            edits.push((field.syntax().text_range(), field_parameter(&name)));
            fields.insert(name);
        }
        let fields: Vec<String> = fields.into_iter().collect();
        // The receiver becomes the field parameters. Their type is left to
        // inference: the fold then reads them at no declared width.
        let field_parameters = fields
            .iter()
            .map(|field| format!("{}: _", field_parameter(field)))
            .collect::<Vec<_>>()
            .join(", ");
        let receiver_edit = match (fields.is_empty(), param_list.params().next()) {
            // No field read: drop the receiver and its comma.
            (true, Some(first)) => (
                TextRange::new(receiver_range.start(), first.syntax().text_range().start()),
                String::new(),
            ),
            _ => (receiver_range, field_parameters),
        };
        edits.push(receiver_edit);
        Some(Self {
            text: apply_edits(body, edits)?,
            receiver_fields: Some(fields),
            parameters,
            components: OnceCell::new(),
            operand_range: None,
        })
    }

    /// This fold with its intermediates held to `operand_range`; see
    /// [`fold_function_value_within`].
    pub(super) fn with_operand_range(self, operand_range: Option<(i128, i128)>) -> Self {
        Self {
            operand_range,
            ..self
        }
    }

    /// The owner's value at `arguments`, called on a receiver whose fields
    /// are `receiver` when it has one. A receiver given to an owner without
    /// one, a missing one, or a field the receiver does not spell is `None`.
    pub(super) fn at(
        &self,
        receiver: Option<&BTreeMap<String, i128>>,
        arguments: &[i128],
    ) -> Option<Folded> {
        let mut values = Vec::with_capacity(arguments.len());
        match (&self.receiver_fields, receiver) {
            (None, None) => {}
            (Some(fields), Some(receiver)) => {
                for field in fields {
                    values.push(*receiver.get(field)?);
                }
            }
            _ => return None,
        }
        values.extend_from_slice(arguments);
        if let Some(value) = fold_function_value_within(&self.text, &values, self.operand_range) {
            return Some(Folded::Scalar(value));
        }
        self.components
            .get_or_init(|| tuple_tail_components(&self.text))
            .as_ref()?
            .iter()
            .map(|component| {
                fold_function_value_within(
                    &component.text,
                    &values,
                    component.operand_range.or(self.operand_range),
                )
            })
            .collect::<Option<Vec<_>>>()
            .map(Folded::Tuple)
    }

    /// The receiver fields this version reads; empty without a receiver.
    pub(super) fn receiver_fields(&self) -> &[String] {
        self.receiver_fields.as_deref().unwrap_or_default()
    }

    pub(super) fn has_receiver(&self) -> bool {
        self.receiver_fields.is_some()
    }

    pub(super) fn parameters(&self) -> usize {
        self.parameters
    }
}

/// `text` with each range replaced; `None` when two ranges overlap.
fn apply_edits(text: &str, mut edits: Vec<(TextRange, String)>) -> Option<String> {
    edits.sort_by_key(|(range, _)| range.start());
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (range, replacement) in edits {
        let (start, end) = (usize::from(range.start()), usize::from(range.end()));
        if start < cursor {
            return None;
        }
        out.push_str(text.get(cursor..start)?);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(text.get(cursor..)?);
    Some(out)
}

/// One component of a tuple tail as its own function.
#[derive(Debug, PartialEq, Eq)]
struct TupleComponent {
    text: String,
    /// For a `bool` component, the parameters' shared declared width its
    /// intermediates must fit (#16400); `None` for an integer component,
    /// whose own return width guards it.
    operand_range: Option<(i128, i128)>,
}

/// One function text per component when the function's tail is a tuple of
/// two or more components and its declared return type is a tuple of the
/// same arity: the tail and the return type are each replaced by the
/// component's. Statements ahead of the tail stay, so a `return` among them
/// fails the component's fold rather than being skipped. A `bool` component
/// names no integer width, so it is held to the parameters' one shared
/// declared width; without one the whole tuple is not read, since exact
/// arithmetic could fold an overflowing version equal to one that does not
/// overflow (#16400).
fn tuple_tail_components(text: &str) -> Option<Vec<TupleComponent>> {
    let parse = parse_clean_source_file(text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let ast::Expr::TupleExpr(tail) = function.body()?.tail_expr()? else {
        return None;
    };
    let ast::Type::TupleType(declared) = function.ret_type()?.ty()? else {
        return None;
    };
    let values: Vec<ast::Expr> = tail.fields().collect();
    let types: Vec<ast::Type> = declared.fields().collect();
    if values.len() < 2 || values.len() != types.len() {
        return None;
    }
    values
        .iter()
        .zip(&types)
        .map(|(value, ty)| {
            let text = apply_edits(
                text,
                vec![
                    (
                        declared.syntax().text_range(),
                        ty.syntax().text().to_string(),
                    ),
                    (
                        tail.syntax().text_range(),
                        value.syntax().text().to_string(),
                    ),
                ],
            )?;
            let operand_range = if ty.syntax().text().to_string().trim() == "bool" {
                Some(bool_payload_operand_range(&text)?)
            } else {
                None
            };
            Some(TupleComponent {
                text,
                operand_range,
            })
        })
        .collect()
}

/// The receiver fields and the argument texts when `operand` is exactly
/// `Type { field: literal, .. }.name(args)`: a record literal of the owner's
/// self type, every spelled field an integer the fold reads. A parenthesized
/// literal reads the same. `None` for any
/// other receiver: a binding, a constructor call or a nested expression may
/// hold field values the assertion does not show.
pub(super) fn literal_receiver_call(
    operand: &str,
    self_type: &str,
    name: &str,
) -> Option<(BTreeMap<String, i128>, Vec<String>)> {
    let wrapped = format!("fn ripr_operand() {{ let _ = {operand}\n; }}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let initializer = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    let ast::Expr::MethodCallExpr(call) = initializer else {
        return None;
    };
    if call.name_ref()?.syntax().text() != name || call.generic_arg_list().is_some() {
        return None;
    }
    let ast::Expr::RecordExpr(record) = strip_parens(call.receiver()?)? else {
        return None;
    };
    let path = record.path()?;
    if path.qualifier().is_some() || path.segment()?.syntax().text() != self_type {
        return None;
    }
    // A functional update (`..rest`) needs no refusal of its own: a field it
    // supplies is not spelled, and a field the owner reads but the literal
    // does not spell leaves the call unread.
    let list = record.record_expr_field_list()?;
    let environment = BTreeMap::new();
    let mut fields = BTreeMap::new();
    for field in list.fields() {
        let name = field_key(&field.name_ref()?.syntax().text().to_string()).to_string();
        // Shorthand (`Acc { base }`) reads a binding, not a literal.
        let value = fold_expression(&field.expr()?.syntax().text().to_string(), &environment)?;
        if fields.insert(name, value).is_some() {
            return None;
        }
    }
    let arguments = call
        .arg_list()?
        .args()
        .map(|argument| argument.syntax().text().to_string())
        .collect();
    Some((fields, arguments))
}

#[cfg(test)]
mod tests;
