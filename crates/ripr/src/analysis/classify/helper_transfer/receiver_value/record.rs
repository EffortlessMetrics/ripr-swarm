//! Receiver values of a struct (#20375, RIPR-SPEC-0158).
//!
//! `n > self.limit` in `fn over(&self, n: u64)` takes one side of its boundary
//! from the receiver the test built: `Quota { limit: 10 }`, or `Quota::new(10)`
//! when that constructor's whole body is the struct literal. [`RecordType`]
//! reads the integer such a receiver stores in one field. A tuple struct,
//! `struct Quota(u64)` with `Self(limit)` in its constructor, reads the same
//! way (#23426).
//!
//! Every other shape answers `None`, so the boundary stays unread:
//!
//! - the struct is declared in the owner's own file at top level, has no
//!   generics, and is the only item of its name in the workspace, with no
//!   macro that writes a `struct $name`;
//! - the compared field is a plain integer, and only attributes known to leave
//!   fields alone sit on the struct and its fields;
//! - the literal has no `..base`, the compared field is an integer literal, and
//!   the other fields are values that cannot run code (a literal, `None` or a
//!   constructor parameter);
//! - a constructor is the type's only inherent function of its name, in the
//!   same file, takes no receiver, and does nothing but build that literal.

use super::{RustIndex, is_identifier};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasModuleItem, HasName},
};
use std::collections::BTreeMap;
use std::path::Path;

/// One struct whose stored integers can be read.
pub(in crate::analysis::classify) struct RecordType {
    name: String,
    field: String,
    file: ast::SourceFile,
    /// Inherent functions of the type in the workspace, by name.
    constructors: BTreeMap<String, usize>,
}

impl RecordType {
    /// The struct `name` as declared in `file`, for reading `field`.
    pub(in crate::analysis::classify) fn read(
        index: &RustIndex,
        file: &Path,
        name: &str,
        field: &str,
    ) -> Option<Self> {
        if !is_identifier(name)
            || !(is_identifier(field) || position(field).is_some())
            || !declared_once(index, name)
        {
            return None;
        }
        let source = &index.files().get(file)?.source;
        let tree = parse_clean_source_file(source)?.tree();
        let declaration = tree.items().find_map(|item| match item {
            ast::Item::Struct(item) if item.name()?.text() == name => Some(item),
            _ => None,
        })?;
        if declaration.generic_param_list().is_some() || !attributes_keep_fields(&declaration) {
            return None;
        }
        let (stored, keeps_fields) = match declaration.field_list()? {
            ast::FieldList::RecordFieldList(fields) => (
                fields
                    .fields()
                    .find(|item| item.name().is_some_and(|found| found.text() == field))?
                    .ty()?,
                fields.fields().all(|item| attributes_keep_fields(&item)),
            ),
            ast::FieldList::TupleFieldList(fields) => (
                fields.fields().nth(position(field)?)?.ty()?,
                fields.fields().all(|item| attributes_keep_fields(&item)),
            ),
        };
        if !keeps_fields || !is_integer_type(&stored.syntax().text().to_string()) {
            return None;
        }
        let mut constructors = BTreeMap::new();
        for function in index.functions().iter() {
            if matches!(&function.item.container, FunctionContainer::Inherent { self_ty } if self_ty == name)
            {
                *constructors.entry(function.name.clone()).or_insert(0) += 1;
            }
        }
        Some(Self {
            name: name.to_string(),
            field: field.to_string(),
            file: tree,
            constructors,
        })
    }

    /// The integer `receiver` stores in the field. `binding` answers the
    /// literal of a name the test binds once.
    pub(in crate::analysis::classify) fn stored_value(
        &self,
        receiver: &str,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let built = single_expression(receiver)?;
        let built = match built {
            ast::Expr::RefExpr(borrow) if borrow.mut_token().is_none() => borrow.expr()?,
            other => other,
        };
        match built {
            ast::Expr::RecordExpr(literal) => {
                self.literal_value(&literal, &BTreeMap::new(), false, binding)
            }
            ast::Expr::CallExpr(call) => self
                .tuple_value(&call, &BTreeMap::new(), false, binding)
                .or_else(|| self.constructed_value(&call, binding)),
            _ => None,
        }
    }

    /// The compared field of a struct literal of this type. `parameters` are
    /// the enclosing constructor's, with the argument each one received.
    fn literal_value(
        &self,
        literal: &ast::RecordExpr,
        parameters: &BTreeMap<String, ast::Expr>,
        in_constructor: bool,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let path = literal.path()?.syntax().text().to_string();
        if path != self.name && !(in_constructor && path == "Self") {
            return None;
        }
        let fields = literal.record_expr_field_list()?;
        if fields.dotdot_token().is_some() {
            return None;
        }
        let mut stored = None;
        for item in fields.fields() {
            if item.attrs().next().is_some() {
                return None;
            }
            let name = item.field_name()?.text().to_string();
            // `limit` alone is `limit: limit`: the reader gives the name back
            // as the expression.
            let written = item.expr()?;
            let value = match plain_name(&written) {
                Some(parameter) if in_constructor => match parameters.get(&parameter) {
                    Some(argument) => argument.clone(),
                    // A constant of the constructor's file is not read, and
                    // must not be looked up among the test's bindings.
                    None if name != self.field && parameter == "None" => continue,
                    None => return None,
                },
                _ => written,
            };
            if name == self.field {
                stored = Some(integer_value(&value, binding)?);
            } else if !runs_no_code(&value, binding) {
                return None;
            }
        }
        stored
    }

    /// [`Self::literal_value`] of a tuple struct, `Type(5)`.
    fn tuple_value(
        &self,
        call: &ast::CallExpr,
        parameters: &BTreeMap<String, ast::Expr>,
        in_constructor: bool,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let compared = position(&self.field)?;
        let callee = call.expr()?.syntax().text().to_string();
        if callee != self.name && !(in_constructor && callee == "Self") {
            return None;
        }
        let mut stored = None;
        for (at, written) in call.arg_list()?.args().enumerate() {
            let value = match plain_name(&written) {
                Some(parameter) if in_constructor => match parameters.get(&parameter) {
                    Some(argument) => argument.clone(),
                    None if at != compared && parameter == "None" => continue,
                    None => return None,
                },
                _ => written,
            };
            if at == compared {
                stored = Some(integer_value(&value, binding)?);
            } else if !runs_no_code(&value, binding) {
                return None;
            }
        }
        stored
    }

    /// The compared field of `Type::ctor(..)`.
    fn constructed_value(
        &self,
        call: &ast::CallExpr,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let callee = call.expr()?.syntax().text().to_string();
        let constructor = callee
            .strip_prefix(self.name.as_str())?
            .strip_prefix("::")
            .filter(|name| is_identifier(name))?;
        if self.constructors.get(constructor) != Some(&1) {
            return None;
        }
        let mut found = self.file.items().filter_map(|item| {
            let ast::Item::Impl(block) = item else {
                return None;
            };
            if block.trait_().is_some() || block.self_ty()?.syntax().text() != self.name.as_str() {
                return None;
            }
            let function = block.assoc_item_list()?.assoc_items().find_map(|item| {
                let ast::AssocItem::Fn(function) = item else {
                    return None;
                };
                (function.name()?.text() == constructor).then_some(function)
            })?;
            Some((block, function))
        });
        let (block, function) = found.next()?;
        if block.generic_param_list().is_some()
            || function.generic_param_list().is_some()
            || function.async_token().is_some()
            || function.unsafe_token().is_some()
            || function.abi().is_some()
            || !attributes_keep_fields(&block)
            || !attributes_keep_fields(&function)
        {
            return None;
        }
        let list = function.param_list()?;
        if list.self_param().is_some() {
            return None;
        }
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        let mut parameters = BTreeMap::new();
        for (position, parameter) in list.params().enumerate() {
            let ast::Pat::IdentPat(pattern) = parameter.pat()? else {
                return None;
            };
            if parameter.attrs().next().is_some()
                || pattern.ref_token().is_some()
                || pattern.pat().is_some()
            {
                return None;
            }
            let argument = arguments.get(position)?.clone();
            if !runs_no_code(&argument, binding) {
                return None;
            }
            parameters.insert(pattern.name()?.text().to_string(), argument);
        }
        if parameters.len() != arguments.len() {
            return None;
        }
        let body = function.body()?.stmt_list()?;
        if body.statements().next().is_some() || body.attrs().next().is_some() {
            return None;
        }
        match body.tail_expr()? {
            ast::Expr::RecordExpr(literal) => {
                self.literal_value(&literal, &parameters, true, binding)
            }
            ast::Expr::CallExpr(literal) => self.tuple_value(&literal, &parameters, true, binding),
            _ => None,
        }
    }
}

/// Whether the workspace declares exactly one item called `name`, and no macro
/// declares a struct under a name of its caller's choosing.
fn declared_once(index: &RustIndex, name: &str) -> bool {
    let mut declarations = 0usize;
    for facts in index.files().values() {
        let source = &facts.source;
        // Masking only blanks text, so a file without either spelling in its
        // raw source has none after it.
        if !source.contains("struct $") && !source.contains(name) {
            continue;
        }
        let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
        if masked.contains("struct $") {
            return false;
        }
        declarations += super::declaration_offsets(&masked, name).count();
        if declarations > 1 {
            return false;
        }
    }
    declarations == 1
}

/// The index of the tuple field `field`, spelled as Rust spells it.
fn position(field: &str) -> Option<usize> {
    field
        .parse::<usize>()
        .ok()
        .filter(|at| at.to_string() == field)
}

/// Attributes that change neither the fields a struct has nor what a function
/// does. An attribute macro could rewrite the item, and a `cfg` could drop it.
fn attributes_keep_fields(item: &impl HasAttrs) -> bool {
    item.attrs()
        .all(|attribute| attribute_keeps_fields(&attribute))
}

/// [`attributes_keep_fields`] for one attribute.
pub(super) fn attribute_keeps_fields(attribute: &ast::Attr) -> bool {
    attribute.path().is_some_and(|path| {
        matches!(
            path.syntax().text().to_string().as_str(),
            "derive"
                | "doc"
                | "allow"
                | "expect"
                | "warn"
                | "deny"
                | "forbid"
                | "deprecated"
                | "track_caller"
                | "rustfmt::skip"
                | "must_use"
                | "inline"
                | "non_exhaustive"
                | "repr"
                | "serde"
        )
    })
}

/// Whether `declared` is a builtin integer type.
pub(in crate::analysis::classify) fn is_integer_type(declared: &str) -> bool {
    super::integer_max(declared).is_some()
        || matches!(declared, "usize" | "isize" | "u128" | "i128")
}

/// The one expression `text` spells.
fn single_expression(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("fn __receiver() {{ ({text}) }}"))?;
    let function = parse.tree().items().find_map(|item| match item {
        ast::Item::Fn(function) => Some(function),
        _ => None,
    })?;
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some() {
        return None;
    }
    match body.tail_expr()? {
        ast::Expr::ParenExpr(inner) => inner.expr(),
        _ => None,
    }
}

/// The name of a plain one-segment path expression.
fn plain_name(expression: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expression else {
        return None;
    };
    let text = path.syntax().text().to_string();
    is_identifier(&text).then_some(text)
}

/// The value of an integer literal, or of a name `binding` reads as one.
fn integer_value(
    expression: &ast::Expr,
    binding: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if let Some(name) = plain_name(expression) {
        return integer_literal(&binding(&name)?);
    }
    integer_literal(&expression.syntax().text().to_string())
}

/// The value of a decimal integer literal: `1024`, `1_024` or `1024u64`.
pub(in crate::analysis::classify) fn integer_literal(text: &str) -> Option<String> {
    let digits = [
        "usize", "isize", "u128", "i128", "u16", "u32", "u64", "i16", "i32", "i64", "u8", "i8",
    ]
    .iter()
    .find_map(|suffix| text.strip_suffix(suffix))
    .unwrap_or(text);
    if !digits.starts_with(|ch: char| ch.is_ascii_digit())
        || !digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
    {
        return None;
    }
    let value: u128 = digits.replace('_', "").parse().ok()?;
    Some(value.to_string())
}

/// Whether evaluating `expression` cannot panic or change anything: a literal,
/// `None`, or a name `binding` reads as a literal.
fn runs_no_code(expression: &ast::Expr, binding: &dyn Fn(&str) -> Option<String>) -> bool {
    match expression {
        ast::Expr::Literal(_) => true,
        _ => plain_name(expression).is_some_and(|name| name == "None" || binding(&name).is_some()),
    }
}
