//! #18865: read a receiver built by a same-file constructor fn through the
//! both-versions fold.
//!
//! `fn is_zero(&self) -> bool { self.0 == 0 }` against a changed
//! `self.0 == 2` returns `false` on both versions for a receiver holding 1.
//! A test spelling that receiver as a literal (`ByteSize(1).is_zero()`) is
//! already read that way (#19009). A test that builds it through the type's
//! own constructor (`ByteSize::b(0)`, where `b` stores `n + 1`) was not: the
//! receiver's stored value is not in the assertion, so the owner stayed
//! unread and infection defaulted to yes.
//!
//! The reading is a rewrite into what the fold already evaluates. A
//! constructor whose tail is `Self(e0, e1, ..)` becomes one free function
//! per field, each returning that field's expression at the field's declared
//! integer type, and a call spelled `Type::name(literal, ..)` supplies the
//! receiver's fields by folding them at its arguments. A plain `let` ahead
//! of the tail (`let n = n + 1;`) is folded the same way, in order, and its
//! name then stands for that value, and a guard that returns another
//! `Self(..)` (`if n > 100 { return Self(100); }`, #20423) is taken or passed
//! by its condition; any other statement leaves the fn unread. The
//! constructors come from the inherent `impl` blocks beside the one tuple
//! `struct` the owner's self type names, and from its one `From` and its
//! `Default` impl or derive there (#20423). Nothing here evaluates
//! anything new, and the callers use the reading only for "the versions
//! agree at this call": it can withhold credit and cannot grant it.

use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::fn_signature::TypeNameBindings;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName},
};
use std::collections::BTreeMap;

use super::{Value, declared_integer_range, fold_expression, fold_function_value_within};

/// The integer types a field may declare. The rewritten function returns the
/// field at this type, so the fold holds the stored value to its width; any
/// other spelling (an alias, a newtype, a generic) leaves the field unread.
const FIELD_INTEGER_TYPES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// The type a `let`-bound name is passed at when its binding declares none.
/// It names no width the fold checks, so the binding's own range check below
/// is the only bound on it.
const UNDECLARED_BINDING_TYPE: &str = "i128";

/// The range an undeclared binding is held to when neither a parameter nor
/// a field declares a width the fold knows.
const NARROWEST_FALLBACK_RANGE: (i128, i128) = (0, i32::MAX as i128);

/// One `let name = value;` ahead of a constructor's tail.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    name: String,
    /// The declared integer type, when the binding spells one.
    ty: Option<String>,
    value: String,
}

/// Each field's declared integer type and stored expression, in declaration
/// order; `None` for a field whose declared type the fold does not read.
type StoredFields = Vec<Option<(String, String)>>;

/// One statement ahead of a constructor's tail.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Let(Binding),
    /// #20423: `if condition { return Self(..); }`.
    Guard {
        condition: String,
        fields: StoredFields,
    },
}

/// One constructor, in the pieces its free-function forms are built from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Constructor {
    /// Each parameter's name and declared type text, in order.
    parameters: Vec<(String, String)>,
    /// The statements ahead of the tail, in order.
    steps: Vec<Step>,
    /// What the tail stores.
    fields: StoredFields,
    /// The narrowest width a parameter or field declares. A binding without
    /// a declared type has a type the compiler infers and this reading does
    /// not, so its value is held to this range: a value inside it overflows
    /// no integer type in play.
    binding_range: (i128, i128),
}

impl Constructor {
    /// The receiver fields at `arguments`, keyed by position.
    fn fields_at(&self, arguments: &[i128]) -> Option<BTreeMap<String, i128>> {
        if arguments.len() != self.parameters.len() {
            return None;
        }
        let mut names: Vec<(String, String, i128)> = self
            .parameters
            .iter()
            .zip(arguments)
            .map(|((name, ty), value)| (name.clone(), ty.clone(), *value))
            .collect();
        for step in &self.steps {
            let binding = match step {
                Step::Let(binding) => binding,
                Step::Guard { condition, fields } => {
                    match fold_value_at(&names, Some("bool"), condition)? {
                        Value::Bool(true) => return Some(stored_values(fields, &names)),
                        Value::Bool(false) => continue,
                        Value::Int(_) => return None,
                    }
                }
            };
            let value = self.binding_value(binding, &names);
            // The binding shadows an earlier name whether or not it is read:
            // an unread one leaves the name unknown to every later fold.
            names.retain(|(name, _, _)| *name != binding.name);
            if let Some(value) = value {
                let ty = binding.ty.as_deref().unwrap_or(UNDECLARED_BINDING_TYPE);
                names.push((binding.name.clone(), ty.to_string(), value));
            }
        }
        Some(stored_values(&self.fields, &names))
    }

    fn binding_value(&self, binding: &Binding, names: &[(String, String, i128)]) -> Option<i128> {
        let value = fold_at(names, binding.ty.as_deref(), &binding.value)?;
        let (low, high) = self.binding_range;
        (binding.ty.is_some() || (low..=high).contains(&value)).then_some(value)
    }
}

/// The value each of `fields` stores with `names` in scope, keyed by position.
/// A field the fold does not read is left out.
fn stored_values(
    fields: &StoredFields,
    names: &[(String, String, i128)],
) -> BTreeMap<String, i128> {
    fields
        .iter()
        .enumerate()
        .filter_map(|(index, field)| {
            let (ty, value) = field.as_ref()?;
            Some((index.to_string(), fold_at(names, Some(ty), value)?))
        })
        .collect()
}

/// [`fold_value_at`], when the value is an integer.
fn fold_at(names: &[(String, String, i128)], ty: Option<&str>, value: &str) -> Option<i128> {
    match fold_value_at(names, ty, value)? {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

/// `value` folded as the body of a free function taking `names` at their
/// values and returning `ty`.
fn fold_value_at(names: &[(String, String, i128)], ty: Option<&str>, value: &str) -> Option<Value> {
    let parameters = names
        .iter()
        .map(|(name, ty, _)| format!("{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let returns = ty.map(|ty| format!(" -> {ty}")).unwrap_or_default();
    let text = format!("fn stored({parameters}){returns} {{\n    {value}\n}}\n");
    let arguments: Vec<i128> = names.iter().map(|(_, _, value)| *value).collect();
    fold_function_value_within(&text, &arguments, None)
}

/// The associated constructor fns of an owner's tuple-struct self type, by
/// name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ReceiverConstructors {
    self_type: String,
    constructors: BTreeMap<String, Constructor>,
    /// #20423: `from` and `default` where the type's one `From` impl and its
    /// `Default` impl or derive supply them and no inherent fn has the name.
    from_traits: BTreeMap<String, Constructor>,
}

impl ReceiverConstructors {
    /// The constructors of `owner`'s self type, read from `source` (the
    /// owner's file), or `None` when none is established.
    ///
    /// Established means: `owner` reads a receiver field, its self type is a
    /// bare name, exactly one type of that name is declared in the file and
    /// it is a tuple `struct` without generics whose fields carry no
    /// attributes (a `cfg` could remove one and shift the rest). It sits in
    /// the same module scope as every inherent `impl` block read here, the
    /// owner's among them. A constructor is an associated fn of those blocks
    /// with no receiver, no generics and no attributes, whose name no other
    /// fn of those blocks shares, and whose tail is `Self(..)` or `Type(..)`
    /// spelling every field. A file that rebinds an integer type name is not
    /// read: the rewritten functions name field and parameter types by their
    /// spelling.
    pub(in crate::analysis) fn beside_owner(source: &str, owner: &FunctionSummary) -> Option<Self> {
        let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
            return None;
        };
        // Cheap refusals before the file is parsed: only an owner that reads
        // a receiver field is read through a constructed receiver, and only
        // a file that spells a tuple literal of the type can hold one.
        if !owner.body.as_str().contains("self.")
            || !(source.contains("Self(") || source.contains(&format!("{self_type}(")))
        {
            return None;
        }
        let parse = parse_clean_source_file_memoized(source)?;
        let root = parse.tree();
        let declaration = sole_declaration(root.syntax(), self_type)?;
        let field_types = tuple_field_types(&declaration)?;
        let scope = declaration.syntax().parent()?;
        if !(ast::SourceFile::can_cast(scope.kind()) || ast::ItemList::can_cast(scope.kind())) {
            return None;
        }
        let bindings = TypeNameBindings::from_source(source);
        if FIELD_INTEGER_TYPES
            .iter()
            .any(|name| bindings.shadows(name))
        {
            return None;
        }
        let blocks: Vec<ast::Impl> = root
            .syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .filter(|block| {
                block.trait_().is_none()
                    && block
                        .self_ty()
                        .is_some_and(|ty| ty.syntax().text().to_string().trim() == *self_type)
            })
            .collect();
        // An inherent block of the name in another scope, or a generic or
        // attributed one, may define or remove a constructor this reading
        // would not see the way the compiler does.
        if blocks.iter().any(|block| {
            block.syntax().parent().as_ref() != Some(&scope)
                || block.generic_param_list().is_some()
                || block.attrs().next().is_some()
        }) {
            return None;
        }
        let functions: Vec<ast::Fn> = blocks
            .iter()
            .filter_map(ast::Impl::assoc_item_list)
            .flat_map(|items| items.assoc_items())
            .filter_map(|item| match item {
                ast::AssocItem::Fn(function) => Some(function),
                _ => None,
            })
            .collect();
        if !functions
            .iter()
            .any(|function| function_is_owner(function, source, owner))
        {
            return None;
        }
        let mut constructors = BTreeMap::new();
        for function in &functions {
            let Some(name) = function.name().map(|name| name.text().to_string()) else {
                continue;
            };
            let shared = functions
                .iter()
                .filter(|other| {
                    other
                        .name()
                        .is_some_and(|other| other.text() == name.as_str())
                })
                .count();
            if shared != 1 {
                continue;
            }
            if let Some(constructor) = constructor_form(function, self_type, &field_types) {
                constructors.insert(name, constructor);
            }
        }
        let mut from_traits = BTreeMap::new();
        for (trait_name, name) in [("From", "from"), ("Default", "default")] {
            if functions
                .iter()
                .any(|function| function.name().is_some_and(|other| other.text() == name))
            {
                continue;
            }
            let written = sole_trait_function(root.syntax(), &scope, self_type, trait_name, name);
            let constructor = match written {
                TraitFunction::One(function) => {
                    constructor_form(&function, self_type, &field_types)
                }
                TraitFunction::None if name == "default" && derives_default(&declaration) => {
                    Some(all_zero(&field_types))
                }
                TraitFunction::None | TraitFunction::Unread => None,
            };
            if let Some(constructor) = constructor {
                from_traits.insert(name.to_string(), constructor);
            }
        }
        if constructors.is_empty() && from_traits.is_empty() {
            return None;
        }
        Some(Self {
            self_type: self_type.clone(),
            constructors,
            from_traits,
        })
    }

    /// The receiver fields `call` builds when it is `Type::name(literal, ..)`
    /// naming one of these constructors, keyed by position as a tuple-struct
    /// literal's are. A field the fold does not read at these arguments is
    /// left out, so an owner that reads it stays unread. `None` for any
    /// other callee, a generic call, an argument count the constructor does
    /// not take or an argument the fold does not read.
    pub(super) fn fields_at(
        &self,
        call: &ast::CallExpr,
        arguments: &[String],
    ) -> Option<BTreeMap<String, i128>> {
        let ast::Expr::PathExpr(callee) = call.expr()? else {
            return None;
        };
        let path = callee.path()?;
        let segment = path.segment()?;
        let qualifier = path.qualifier()?;
        if segment.generic_arg_list().is_some()
            || qualifier.qualifier().is_some()
            || qualifier.segment()?.generic_arg_list().is_some()
            || qualifier.syntax().text() != self.self_type.as_str()
        {
            return None;
        }
        let name = segment.name_ref()?.text().to_string();
        let constructor = self
            .constructors
            .get(&name)
            .or_else(|| self.from_traits.get(&name))?;
        constructor.fields_at(&folded_arguments(arguments)?)
    }

    /// #20423: the receiver fields `argument.into()` builds where the self
    /// type is the target, through the type's one `From` impl.
    pub(super) fn fields_converted_from(&self, argument: &str) -> Option<BTreeMap<String, i128>> {
        self.from_traits
            .get("from")?
            .fields_at(&folded_arguments(&[argument.to_string()])?)
    }
}

fn folded_arguments(arguments: &[String]) -> Option<Vec<i128>> {
    let environment = BTreeMap::new();
    arguments
        .iter()
        .map(|argument| fold_expression(argument, &environment))
        .collect()
}

/// What a file holds of one trait fn for a type.
enum TraitFunction {
    None,
    One(ast::Fn),
    /// More than one impl, or one the reading does not follow.
    Unread,
}

/// The fn `name` of the one impl of `trait_name` for `self_type` under `root`,
/// which sits in the type's own `scope` with no generics and no attributes.
/// `From` with two source types has two impls, and the call alone does not
/// say which one it means.
fn sole_trait_function(
    root: &SyntaxNode,
    scope: &SyntaxNode,
    self_type: &str,
    trait_name: &str,
    name: &str,
) -> TraitFunction {
    let last_segment = |ty: ast::Type| match ty {
        ast::Type::PathType(path) => path
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string()),
        _ => None,
    };
    let mut blocks = root
        .descendants()
        .filter_map(ast::Impl::cast)
        .filter(|block| {
            block.trait_().and_then(last_segment).as_deref() == Some(trait_name)
                && block.self_ty().and_then(last_segment).as_deref() == Some(self_type)
        });
    let block = match (blocks.next(), blocks.next()) {
        (None, _) => return TraitFunction::None,
        (Some(block), None) => block,
        (Some(_), Some(_)) => return TraitFunction::Unread,
    };
    if block.syntax().parent().as_ref() != Some(scope)
        || block.generic_param_list().is_some()
        || block.attrs().next().is_some()
    {
        return TraitFunction::Unread;
    }
    let mut functions = block
        .assoc_item_list()
        .into_iter()
        .flat_map(|items| items.assoc_items())
        .filter_map(|item| match item {
            ast::AssocItem::Fn(function)
                if function.name().is_some_and(|other| other.text() == name) =>
            {
                Some(function)
            }
            _ => None,
        });
    match (functions.next(), functions.next()) {
        (Some(function), None) => TraitFunction::One(function),
        _ => TraitFunction::Unread,
    }
}

/// Whether a plain `#[derive(..)]` on `declaration` names `Default`.
fn derives_default(declaration: &ast::Struct) -> bool {
    declaration.attrs().any(|attribute| {
        let text = attribute.syntax().text().to_string();
        let compact: String = text.split_whitespace().collect();
        compact
            .strip_prefix("#[derive(")
            .and_then(|rest| rest.strip_suffix(")]"))
            .is_some_and(|names| {
                names
                    .split(',')
                    .any(|name| name.rsplit("::").next() == Some("Default"))
            })
    })
}

/// The constructor a derived `Default` is: every integer field zero.
fn all_zero(field_types: &[String]) -> Constructor {
    Constructor {
        parameters: Vec::new(),
        steps: Vec::new(),
        fields: field_types
            .iter()
            .map(|ty| {
                FIELD_INTEGER_TYPES
                    .contains(&ty.as_str())
                    .then(|| (ty.clone(), "0".to_string()))
            })
            .collect(),
        binding_range: NARROWEST_FALLBACK_RANGE,
    }
}

/// The one `struct` named `name`, when no other struct, enum, union or type
/// alias in the file shares the name: a second declaration in another module
/// could be the one a bare name in some scope means.
fn sole_declaration(root: &SyntaxNode, name: &str) -> Option<ast::Struct> {
    let named = |item: Option<ast::Name>| item.is_some_and(|item| item.text() == name);
    let mut structs = root
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|item| named(item.name()));
    let (Some(declaration), None) = (structs.next(), structs.next()) else {
        return None;
    };
    let other = root.descendants().any(|node| {
        ast::Enum::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Union::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::TypeAlias::cast(node).is_some_and(|item| named(item.name()))
    });
    (!other).then_some(declaration)
}

/// Each field's declared type text when `declaration` is a tuple struct
/// without generics, attributes on the struct that could remove it aside
/// (`derive`, `repr` and doc comments are plain), and no attribute on a field.
fn tuple_field_types(declaration: &ast::Struct) -> Option<Vec<String>> {
    if declaration.generic_param_list().is_some() || declaration.where_clause().is_some() {
        return None;
    }
    let Some(ast::FieldList::TupleFieldList(fields)) = declaration.field_list() else {
        return None;
    };
    let types = fields
        .fields()
        .map(|field| {
            if field.attrs().next().is_some() {
                return None;
            }
            Some(field.ty()?.syntax().text().to_string().trim().to_string())
        })
        .collect::<Option<Vec<_>>>()?;
    (!types.is_empty()).then_some(types)
}

/// Whether `function` is `owner`: the same name, starting within the owner's
/// recorded lines.
fn function_is_owner(function: &ast::Fn, source: &str, owner: &FunctionSummary) -> bool {
    let Some(name) = function.name() else {
        return false;
    };
    if name.text() != owner.name {
        return false;
    }
    let offset: usize = name.syntax().text_range().start().into();
    let line = source.get(..offset).map_or(0, |head| {
        head.bytes().filter(|byte| *byte == b'\n').count() + 1
    });
    (owner.start_line..=owner.end_line).contains(&line)
}

/// `function` read as a constructor: no receiver, no generics, no
/// attributes, plainly named parameters, a tail that is `Self(..)` or
/// `Type(..)` with one argument per field, and nothing ahead of the tail but
/// plain `let name = value;` bindings and guards that return another such
/// value. Any other statement (an item, a call, a `let` with a pattern, `mut`
/// or `else`) leaves the fn unread: it could change what the tail stores in a
/// way this reading does not follow.
fn constructor_form(
    function: &ast::Fn,
    self_type: &str,
    field_types: &[String],
) -> Option<Constructor> {
    let param_list = function.param_list()?;
    if param_list.self_param().is_some()
        || function.generic_param_list().is_some()
        || function.where_clause().is_some()
        || function.attrs().next().is_some()
        || function.async_token().is_some()
    {
        return None;
    }
    function.ret_type()?.ty()?;
    let parameters = param_list
        .params()
        .map(|param| {
            let name = plain_binding_name(&param.pat()?)?;
            Some((name, param.ty()?.syntax().text().to_string()))
        })
        .collect::<Option<Vec<_>>>()?;
    let body = function.body()?;
    let steps = body
        .statements()
        .map(|statement| {
            let binding = match statement {
                ast::Stmt::LetStmt(binding) => binding,
                ast::Stmt::ExprStmt(guard) => {
                    return returning_guard(&guard.expr()?, self_type, field_types);
                }
                ast::Stmt::Item(_) => return None,
            };
            if binding.let_else().is_some() || binding.attrs().next().is_some() {
                return None;
            }
            let name = plain_binding_name(&binding.pat()?)?;
            if name == "Self" || name == self_type {
                return None;
            }
            let ty = match binding.ty() {
                Some(ty) => {
                    let ty = ty.syntax().text().to_string().trim().to_string();
                    if !FIELD_INTEGER_TYPES.contains(&ty.as_str()) {
                        return None;
                    }
                    Some(ty)
                }
                None => None,
            };
            Some(Step::Let(Binding {
                name,
                ty,
                value: binding.initializer()?.syntax().text().to_string(),
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    let fields = stored_fields(&body.tail_expr()?, self_type, field_types)?;
    let binding_range = parameters
        .iter()
        .map(|(_, ty)| ty)
        .chain(field_types)
        .filter_map(|ty| declared_integer_range(ty))
        .reduce(|(low, high), (other_low, other_high)| (low.max(other_low), high.min(other_high)))
        .unwrap_or(NARROWEST_FALLBACK_RANGE);
    Some(Constructor {
        parameters,
        steps,
        fields,
        binding_range,
    })
}

/// What `built` stores when it is `Self(..)` or `Type(..)` with one argument
/// per field.
fn stored_fields(
    built: &ast::Expr,
    self_type: &str,
    field_types: &[String],
) -> Option<StoredFields> {
    let ast::Expr::CallExpr(tail) = built else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = tail.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let segment = path.segment()?;
    let spelled = segment.syntax().text().to_string();
    if path.qualifier().is_some()
        || segment.generic_arg_list().is_some()
        || !(spelled == "Self" || spelled == self_type)
    {
        return None;
    }
    let values: Vec<ast::Expr> = tail.arg_list()?.args().collect();
    if values.len() != field_types.len() {
        return None;
    }
    Some(
        values
            .iter()
            .zip(field_types)
            .map(|(value, ty)| {
                FIELD_INTEGER_TYPES
                    .contains(&ty.as_str())
                    .then(|| (ty.clone(), value.syntax().text().to_string()))
            })
            .collect(),
    )
}

/// #20423: `statement` read as `if condition { return Self(..); }` with no
/// `else` and nothing else in the block.
fn returning_guard(statement: &ast::Expr, self_type: &str, field_types: &[String]) -> Option<Step> {
    let ast::Expr::IfExpr(guard) = statement else {
        return None;
    };
    if guard.else_branch().is_some() || guard.attrs().next().is_some() {
        return None;
    }
    let block = guard.then_branch()?.stmt_list()?;
    let mut statements = block.statements();
    let returned = match (statements.next(), statements.next(), block.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(statement)), None, None) => statement.expr()?,
        (None, None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::ReturnExpr(returned) = returned else {
        return None;
    };
    Some(Step::Guard {
        condition: guard.condition()?.syntax().text().to_string(),
        fields: stored_fields(&returned.expr()?, self_type, field_types)?,
    })
}

/// The name `pattern` binds when it is one plain identifier: no `mut`, no
/// `ref`, no subpattern.
fn plain_binding_name(pattern: &ast::Pat) -> Option<String> {
    let ast::Pat::IdentPat(ident) = pattern else {
        return None;
    };
    if ident.pat().is_some() || ident.mut_token().is_some() || ident.ref_token().is_some() {
        return None;
    }
    Some(ident.name()?.text().to_string())
}

#[cfg(test)]
mod tests;
