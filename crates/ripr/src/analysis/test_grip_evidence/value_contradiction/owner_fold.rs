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
//! fold already evaluates: `self.field` or `p.field` becomes a parameter, and
//! a tuple tail becomes one function per component. Nothing here evaluates
//! anything new.
//!
//! - #14840: a free function reading named fields of a record parameter
//!   (`p.x * 2`), called with a record literal the test spells
//!   (`scale(P { x: 0 })`); each field read becomes a parameter, as a
//!   receiver's does.
//!
//! The readings support "the versions agree at this call" and "the versions
//! differ somewhere". Neither supports "this exact assertion separates them":
//! the callers leave a differing receiver call or tuple unread, so the
//! readings can withhold credit and cannot grant it.

use super::constructor_receiver::ReceiverConstructors;
use super::{
    FoldHelpers, Value, bool_payload_operand_range, fold_expression,
    fold_function_value_with_helpers, strip_parens,
};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, TextRange,
    ast::{self, HasArgList, HasGenericArgs, HasName},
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

/// What every parameter generated for a record parameter's field starts
/// with; refused in an owner that already spells it, like the receiver's.
pub(super) const RECORD_PARAMETER_PREFIX: &str = "ripr_record_field_";

/// One record parameter the free form reads through its fields (#14840).
#[derive(Clone, Debug, PartialEq, Eq)]
struct RecordParameter {
    /// The parameter's position among the owner's own parameters.
    index: usize,
    /// The record type the parameter declares (`P` in `p: P` or `p: &P`).
    type_name: String,
    /// Whether the parameter takes the record by shared reference.
    by_reference: bool,
    /// The fields the body reads, sorted; each is one free parameter.
    fields: Vec<String>,
}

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
    /// The record parameters read through their fields, by position.
    records: Vec<RecordParameter>,
    /// One free function per component of a tuple tail, read on first use,
    /// with the operand width a `bool` component's fold is held to.
    components: OnceCell<Option<Vec<TupleComponent>>>,
    /// The width every integer the fold produces must fit when the return
    /// type names none (a peeled `bool` payload, #16400); `None` otherwise.
    operand_range: Option<(i128, i128)>,
    /// #18353: the helper calls this fold may evaluate; empty (the default)
    /// stops at every call.
    helpers: FoldHelpers,
}

impl OwnerFold {
    /// The owner as the free function that the fold evaluates.
    pub(super) fn text(&self) -> &str {
        &self.text
    }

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
        if body.contains(RECORD_PARAMETER_PREFIX) {
            return None;
        }
        let mut edits: Vec<(TextRange, String)> = Vec::new();
        let records = record_parameters(&function, &param_list, &mut edits);
        let Some(receiver) = param_list.self_param() else {
            return Some(Self {
                text: apply_edits(body, edits)?,
                receiver_fields: None,
                parameters,
                records,
                components: OnceCell::new(),
                operand_range: None,
                helpers: FoldHelpers::default(),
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
            // `self` must be the whole base of `self.name` or `self.0`: a bare
            // `self` (passed on, compared, returned), `self.method()` or a
            // `self` inside a macro's tokens is not a field value.
            let path_expr = token.parent_ancestors().find_map(ast::PathExpr::cast)?;
            if path_expr.syntax().text_range() != token.text_range() {
                return None;
            }
            let field = path_expr.syntax().parent().and_then(ast::FieldExpr::cast)?;
            // #19009: a tuple field (`self.0`) is keyed by its index; a
            // receiver the test spells as `Type(2)` supplies it by position.
            let name = field.name_ref()?;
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
            records,
            components: OnceCell::new(),
            operand_range: None,
            helpers: FoldHelpers::default(),
        })
    }

    /// This fold with its intermediates held to `operand_range`; see
    /// [`super::fold_function_value_within`].
    pub(super) fn with_operand_range(self, operand_range: Option<(i128, i128)>) -> Self {
        Self {
            operand_range,
            ..self
        }
    }

    /// This fold also evaluating a bare call to one of `helpers` (#18353),
    /// and the owner's calls of itself through this version's own text when
    /// they ask for it (#20229).
    pub(super) fn with_helpers(self, helpers: FoldHelpers) -> Self {
        let helpers = helpers.for_version(&self.text);
        Self { helpers, ..self }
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
        if let Some(own) = self.helpers.self_calls() {
            own.restart();
        }
        if let Some(value) = fold_function_value_with_helpers(
            &self.text,
            &values,
            self.operand_range,
            Some(&self.helpers),
        ) {
            return Some(Folded::Scalar(value));
        }
        self.components
            .get_or_init(|| tuple_tail_components(&self.text))
            .as_ref()?
            .iter()
            .map(|component| {
                fold_function_value_with_helpers(
                    &component.text,
                    &values,
                    component.operand_range.or(self.operand_range),
                    Some(&self.helpers),
                )
            })
            .collect::<Option<Vec<_>>>()
            .map(Folded::Tuple)
    }

    /// The receiver fields this version reads; empty without a receiver.
    pub(super) fn receiver_fields(&self) -> &[String] {
        self.receiver_fields.as_deref().unwrap_or_default()
    }

    /// Whether this version's return and parameter types are all fixed-width
    /// integers whose range the fold enforces (#19069).
    pub(super) fn has_fixed_width_integer_signature(&self) -> bool {
        super::has_fixed_width_integer_signature(&self.text)
    }

    pub(super) fn has_receiver(&self) -> bool {
        self.receiver_fields.is_some()
    }

    /// The free form's own parameter count: each record parameter counts
    /// once per field it reads. [`Self::at`] takes this many arguments.
    pub(super) fn flat_parameters(&self) -> usize {
        self.parameters
            + self
                .records
                .iter()
                .map(|record| record.fields.len())
                .sum::<usize>()
            - self.records.len()
    }

    /// Whether a record parameter is read through its fields. A call that
    /// spells one is read only to withhold credit (#14840).
    pub(super) fn has_record_parameters(&self) -> bool {
        !self.records.is_empty()
    }

    /// Whether `other` reads the same record parameters through the same
    /// fields, so one flattened argument list means the same to both.
    pub(super) fn same_record_layout(&self, other: &Self) -> bool {
        self.records == other.records
    }

    /// The flattened arguments [`Self::at`] takes for a call spelling
    /// `arguments`: each folds as an integer, except a record parameter's,
    /// which must be a literal of its type (`P { x: 0 }`, or `&P { x: 0 }`
    /// for a reference) spelling every field the body reads as an integer
    /// the fold reads. `None` for any other argument.
    pub(super) fn call_values(&self, arguments: &[String]) -> Option<Vec<i128>> {
        if arguments.len() != self.parameters {
            return None;
        }
        let environment = BTreeMap::new();
        let mut values = Vec::with_capacity(self.flat_parameters());
        for (index, argument) in arguments.iter().enumerate() {
            match self.records.iter().find(|record| record.index == index) {
                None => values.push(fold_expression(argument, &environment)?),
                Some(record) => {
                    let spelled = record_argument_fields(argument, record)?;
                    for field in &record.fields {
                        values.push(*spelled.get(field)?);
                    }
                }
            }
        }
        Some(values)
    }
}

/// #14840: the parameters `function` reads only through named fields
/// (`p.x`), each declared as one plain record type by value or by shared
/// reference and bound by a plain name no other pattern in the body
/// rebinds. Each field read and the parameter itself get an edit into
/// `edits`; any other parameter is left as it is.
fn record_parameters(
    function: &ast::Fn,
    param_list: &ast::ParamList,
    edits: &mut Vec<(TextRange, String)>,
) -> Vec<RecordParameter> {
    let mut records = Vec::new();
    let Some(body) = function.body() else {
        return records;
    };
    for (index, param) in param_list.params().enumerate() {
        let Some(ast::Pat::IdentPat(ident)) = param.pat() else {
            continue;
        };
        if ident.mut_token().is_some() || ident.ref_token().is_some() || ident.pat().is_some() {
            continue;
        }
        let Some(name) = ident.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let (path, by_reference) = match param.ty() {
            Some(ast::Type::PathType(path)) => (path, false),
            Some(ast::Type::RefType(reference)) if reference.mut_token().is_none() => {
                match reference.ty() {
                    Some(ast::Type::PathType(path)) => (path, true),
                    _ => continue,
                }
            }
            _ => continue,
        };
        let Some(path) = path.path() else {
            continue;
        };
        let Some(segment) = path.segment() else {
            continue;
        };
        if path.qualifier().is_some() || segment.generic_arg_list().is_some() {
            continue;
        }
        let type_name = segment.syntax().text().to_string();
        // Another binding of the same name (`let p = ..`, a closure's `|p|`)
        // would make a later `p.x` read something else.
        if body
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|other| {
                other
                    .name()
                    .is_some_and(|other| other.text() == name.as_str())
            })
        {
            continue;
        }
        let mut reads = Vec::new();
        let mut fields = BTreeSet::new();
        let mut plain = true;
        for path_expr in body.syntax().descendants().filter_map(ast::PathExpr::cast) {
            let Some(used) = path_expr.path() else {
                continue;
            };
            if used.qualifier().is_some() || used.syntax().text() != name.as_str() {
                continue;
            }
            let field = path_expr
                .syntax()
                .parent()
                .and_then(ast::FieldExpr::cast)
                .and_then(|field| Some((field.name_ref()?, field)));
            let Some((field_name, field)) = field else {
                plain = false;
                break;
            };
            let field_name = field_name.syntax().text().to_string();
            if field_name.parse::<u64>().is_ok() {
                plain = false;
                break;
            }
            let key = field_key(&field_name).to_string();
            reads.push((
                field.syntax().text_range(),
                record_field_parameter(index, &key),
            ));
            fields.insert(key);
        }
        if !plain || fields.is_empty() {
            continue;
        }
        let fields: Vec<String> = fields.into_iter().collect();
        edits.extend(reads);
        edits.push((
            param.syntax().text_range(),
            fields
                .iter()
                .map(|field| format!("{}: _", record_field_parameter(index, field)))
                .collect::<Vec<_>>()
                .join(", "),
        ));
        records.push(RecordParameter {
            index,
            type_name,
            by_reference,
            fields,
        });
    }
    records
}

/// The parameter a record parameter's field becomes in the free form,
/// named by the parameter's position: a field name never starts with a
/// digit, so `p_x.y` and `p.x_y` cannot both become one name.
fn record_field_parameter(index: usize, field: &str) -> String {
    format!("{RECORD_PARAMETER_PREFIX}{index}_{field}")
}

/// The integer fields `argument` spells when it is a record literal of
/// `record`'s type, borrowed exactly when the parameter is a reference.
fn record_argument_fields(
    argument: &str,
    record: &RecordParameter,
) -> Option<BTreeMap<String, i128>> {
    let wrapped = format!("fn ripr_operand() {{ let _ = {argument}\n; }}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let initializer = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    let literal = match (strip_parens(initializer)?, record.by_reference) {
        (ast::Expr::RefExpr(reference), true) if reference.mut_token().is_none() => {
            strip_parens(reference.expr()?)?
        }
        (ast::Expr::RefExpr(_), _) | (_, true) => return None,
        (literal, false) => literal,
    };
    let ast::Expr::RecordExpr(literal) = literal else {
        return None;
    };
    record_literal_fields(&literal, &record.type_name)
}

/// The integer field values a record literal of `type_name` spells, keyed
/// without a raw `r#` prefix. `None` for another type, a field spelled twice
/// or a field value the fold does not read (a shorthand reads a binding).
/// A field the literal leaves to a functional update (`..rest`) is simply
/// not spelled.
fn record_literal_fields(
    record: &ast::RecordExpr,
    type_name: &str,
) -> Option<BTreeMap<String, i128>> {
    let path = record.path()?;
    if path.qualifier().is_some() || path.segment()?.syntax().text() != type_name {
        return None;
    }
    let list = record.record_expr_field_list()?;
    let environment = BTreeMap::new();
    let mut fields = BTreeMap::new();
    for field in list.fields() {
        let name = field_key(&field.name_ref()?.syntax().text().to_string()).to_string();
        let value = fold_expression(&field.expr()?.syntax().text().to_string(), &environment)?;
        if fields.insert(name, value).is_some() {
            return None;
        }
    }
    Some(fields)
}

/// `text` with each range replaced; `None` when two ranges overlap.
pub(super) fn apply_edits(text: &str, mut edits: Vec<(TextRange, String)>) -> Option<String> {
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
    let parse = parse_clean_source_file_memoized(text)?;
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
/// self type, every spelled field an integer the fold reads. A tuple-struct
/// literal (`Type(2).name(args)`, #19009) reads the same, keyed by position. A parenthesized
/// literal reads the same. `None` for any
/// other receiver: a binding, a constructor call or a nested expression may
/// hold field values the assertion does not show.
#[cfg(test)]
pub(super) fn literal_receiver_call(
    operand: &str,
    self_type: &str,
    name: &str,
) -> Option<(BTreeMap<String, i128>, Vec<String>)> {
    receiver_call(operand, self_type, name, None)
}

/// [`literal_receiver_call`], also reading a receiver built by one of the
/// self type's own `constructors` at literal arguments (`Type::new(2)`,
/// #18865), whose fields are the constructor's folded at those arguments.
pub(super) fn receiver_call(
    operand: &str,
    self_type: &str,
    name: &str,
    constructors: Option<&ReceiverConstructors>,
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
    let receiver = peel_result_accessor(strip_parens(call.receiver()?)?)?;
    let record = match receiver {
        ast::Expr::RecordExpr(record) => record,
        ast::Expr::CallExpr(constructor) => {
            let fields = tuple_literal_fields(&constructor, self_type).or_else(|| {
                constructors.and_then(|constructors| constructors.fields_at(&constructor))
            })?;
            return Some((fields, call_argument_texts(&call)?));
        }
        _ => return None,
    };
    // A functional update (`..rest`) needs no refusal of its own: a field it
    // supplies is not spelled, and a field the owner reads but the literal
    // does not spell leaves the call unread.
    let fields = record_literal_fields(&record, self_type)?;
    Some((fields, call_argument_texts(&call)?))
}

/// Whether `.name()` written after `expression` is called on all of it: true
/// for `f(1)`, false for `a + f(1)` (#22396).
pub(super) fn takes_a_suffix(expression: &str) -> bool {
    let wrapped = format!("fn ripr_operand() {{ let _ = {expression}\n; }}");
    parse_clean_source_file_memoized(&wrapped)
        .and_then(|parse| {
            let mut binding = parse.tree().syntax().descendants();
            binding.find_map(ast::LetStmt::cast)?.initializer()
        })
        .is_some_and(|expression| {
            matches!(
                expression,
                ast::Expr::CallExpr(_)
                    | ast::Expr::MethodCallExpr(_)
                    | ast::Expr::PathExpr(_)
                    | ast::Expr::RecordExpr(_)
                    | ast::Expr::Literal(_)
                    | ast::Expr::ParenExpr(_)
                    | ast::Expr::FieldExpr(_)
                    | ast::Expr::TryExpr(_)
                    | ast::Expr::AwaitExpr(_)
            )
        })
}

/// #22396: a method call on `ctor(..).unwrap()` or `ctor(..).expect("..")`
/// reads the same receiver fields as the inner constructor call.
fn peel_result_accessor(mut expr: ast::Expr) -> Option<ast::Expr> {
    loop {
        let ast::Expr::MethodCallExpr(call) = &expr else {
            return Some(expr);
        };
        let Some(method) = call.name_ref() else {
            return Some(expr);
        };
        let method = method.text();
        let args: Vec<_> = call
            .arg_list()
            .map(|list| list.args().collect())
            .unwrap_or_default();
        if method == "unwrap" && args.is_empty() {
            expr = call.receiver()?;
            continue;
        }
        if method == "expect" && args.len() == 1 {
            let argument = args[0].syntax().text().to_string();
            let argument = argument.trim();
            if argument.len() >= 2 && argument.starts_with('"') && argument.ends_with('"') {
                expr = call.receiver()?;
                continue;
            }
        }
        return Some(expr);
    }
}

fn call_argument_texts(call: &ast::MethodCallExpr) -> Option<Vec<String>> {
    Some(
        call.arg_list()?
            .args()
            .map(|argument| argument.syntax().text().to_string())
            .collect(),
    )
}

/// #19009: the integer fields a tuple-struct literal of `type_name` spells
/// (`Unicode(2)`), keyed by position as [`OwnerFold::read`] keys `self.0`.
/// `None` for another or a qualified path, a generic call, or a field value
/// the fold does not read. The callee is matched by name only: an owner that
/// reads `self.0` has a tuple-struct self type, whose constructor is that
/// name, and a test scope that rebinds the name calls something other than
/// the owner, where withholding credit is still right. The reading withholds
/// and never grants.
fn tuple_literal_fields(call: &ast::CallExpr, type_name: &str) -> Option<BTreeMap<String, i128>> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let segment = path.segment()?;
    if path.qualifier().is_some()
        || segment.generic_arg_list().is_some()
        || segment.syntax().text() != type_name
    {
        return None;
    }
    let environment = BTreeMap::new();
    call.arg_list()?
        .args()
        .enumerate()
        .map(|(index, argument)| {
            let value = fold_expression(&argument.syntax().text().to_string(), &environment)?;
            Some((index.to_string(), value))
        })
        .collect()
}

#[cfg(test)]
mod tests;
