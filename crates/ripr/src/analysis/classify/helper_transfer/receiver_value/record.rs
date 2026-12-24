//! Receiver values of a named-field struct (#20375, RIPR-SPEC-0158).
//!
//! `n > self.limit` in `fn over(&self, n: u64)` takes one side of its boundary
//! from the receiver the test built: `Quota { limit: 10 }`, or `Quota::new(10)`
//! when that constructor's whole body is the struct literal. [`RecordType`]
//! reads the integer such a receiver stores in one field.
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
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasModuleItem, HasName},
};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;

/// One named-field struct whose stored integers can be read.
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
        if !is_identifier(name) || !is_identifier(field) || !declared_once(index, name) {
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
        let ast::FieldList::RecordFieldList(fields) = declaration.field_list()? else {
            return None;
        };
        if !fields.fields().all(|item| attributes_keep_fields(&item)) {
            return None;
        }
        let stored = fields
            .fields()
            .find(|item| item.name().is_some_and(|found| found.text() == field))?;
        if !is_integer_type(&stored.ty()?.syntax().text().to_string()) {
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
            ast::Expr::CallExpr(call) => self.constructed_value(&call, binding),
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
        let Some(ast::Expr::RecordExpr(literal)) = body.tail_expr() else {
            return None;
        };
        if body.statements().next().is_some() || body.attrs().next().is_some() {
            return None;
        }
        self.literal_value(&literal, &parameters, true, binding)
    }
}

/// What `owner`'s file declares that decides the value a receiver of its type
/// stores, and the constant it is compared with (#20375).
pub(in crate::analysis::classify) struct ReceiverOrigins {
    structs: Vec<RangeInclusive<usize>>,
    constructors: Vec<Origin>,
    constants: Vec<Origin>,
}

struct Origin {
    name: String,
    text: String,
    lines: RangeInclusive<usize>,
}

impl ReceiverOrigins {
    /// `None` when the owner is not an inherent method, or its file cannot be
    /// read.
    pub(in crate::analysis::classify) fn read(
        index: &RustIndex,
        owner: &FunctionSummary,
    ) -> Option<Self> {
        let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
            return None;
        };
        let constructors = index
            .functions()
            .iter()
            .filter(|function| {
                function.file == owner.file
                    && !function.item.has_self_param
                    && matches!(&function.item.container, FunctionContainer::Inherent { self_ty: built } if built == self_ty)
            })
            .map(|function| Origin {
                name: function.name.clone(),
                text: function.body.to_string(),
                lines: function.start_line..=function.end_line,
            })
            .collect();
        let files = index.files();
        let source = &files.get(&owner.file)?.source;
        let file = parse_clean_source_file(source)?.tree();
        let line = |at: ra_ap_syntax::TextSize| source[..usize::from(at)].matches('\n').count() + 1;
        let mut structs = Vec::new();
        let mut constants = Vec::new();
        for node in file.syntax().descendants() {
            let range = node.text_range();
            if let Some(item) = ast::Struct::cast(node.clone()) {
                // Doc comments and derives above the keyword store nothing.
                if let Some(keyword) = item.struct_token()
                    && item
                        .name()
                        .is_some_and(|name| name.text() == self_ty.as_str())
                {
                    structs.push(line(keyword.text_range().start())..=line(range.end()));
                }
            } else if let Some(name) = ast::Const::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::Static::cast(node.clone()).and_then(|item| item.name()))
            {
                constants.push(Origin {
                    name: name.text().to_string(),
                    text: String::new(),
                    lines: line(name.syntax().text_range().start())..=line(range.end()),
                });
            }
        }
        Some(Self {
            structs,
            constructors,
            constants,
        })
    }

    /// Whether one of the `changed` lines declares the type, a constructor
    /// `test_body` names, or a constant that `owner_body` or such a constructor
    /// names.
    pub(in crate::analysis::classify) fn changed_for(
        &self,
        owner_body: &str,
        test_body: &str,
        changed: &[usize],
    ) -> bool {
        let touched =
            |lines: &RangeInclusive<usize>| changed.iter().any(|line| lines.contains(line));
        let used: Vec<&Origin> = self
            .constructors
            .iter()
            .filter(|constructor| names(test_body, &constructor.name))
            .collect();
        self.structs.iter().any(touched)
            || used.iter().any(|constructor| touched(&constructor.lines))
            || self.constants.iter().any(|constant| {
                touched(&constant.lines)
                    && (names(owner_body, &constant.name)
                        || used
                            .iter()
                            .any(|constructor| names(&constructor.text, &constant.name)))
            })
    }
}

/// Whether `text` contains `name` as a whole identifier.
fn names(text: &str, name: &str) -> bool {
    text.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .any(|word| word == name)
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

/// Attributes that change neither the fields a struct has nor what a function
/// does. An attribute macro could rewrite the item, and a `cfg` could drop it.
fn attributes_keep_fields(item: &impl HasAttrs) -> bool {
    item.attrs().all(|attribute| {
        let Some(path) = attribute.path() else {
            return false;
        };
        matches!(
            path.syntax().text().to_string().as_str(),
            "derive"
                | "doc"
                | "allow"
                | "expect"
                | "warn"
                | "deny"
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
