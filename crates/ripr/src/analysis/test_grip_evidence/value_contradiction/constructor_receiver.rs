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
//! name then stands for that value; any other statement leaves the fn
//! unread. The constructors come from the inherent `impl` blocks beside the
//! one tuple `struct` the owner's self type names. Nothing here evaluates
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

/// Field expressions for one `from_str` string-literal arm (#22396).
type StringArmFields = Vec<Option<(String, String)>>;
/// `from_str` arms keyed by their string literal.
type StringArmMap = BTreeMap<String, StringArmFields>;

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

/// One constructor, in the pieces its free-function forms are built from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Constructor {
    /// Each parameter's name and declared type text, in order.
    parameters: Vec<(String, String)>,
    /// The `let` bindings ahead of the tail, in order.
    bindings: Vec<Binding>,
    /// Each field's declared integer type and tail expression, in
    /// declaration order; `None` for a field whose declared type the fold
    /// does not read.
    fields: Vec<Option<(String, String)>>,
    /// #22396: when the sole parameter is a string, each asserted literal
    /// maps to the field expressions of its matching `match` arm.
    string_arms: Option<StringArmMap>,
    /// The narrowest width a parameter or field declares. A binding without
    /// a declared type has a type the compiler infers and this reading does
    /// not, so its value is held to this range: a value inside it overflows
    /// no integer type in play.
    binding_range: (i128, i128),
}

impl Constructor {
    /// The receiver fields at a string literal argument (#22396).
    fn fields_at_string(&self, key: &str) -> Option<BTreeMap<String, i128>> {
        let arms = self.string_arms.as_ref()?;
        let fields = arms.get(key)?;
        Self::fold_fields(fields, &[])
    }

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
        for binding in &self.bindings {
            let value = self.binding_value(binding, &names);
            // The binding shadows an earlier name whether or not it is read:
            // an unread one leaves the name unknown to every later fold.
            names.retain(|(name, _, _)| *name != binding.name);
            if let Some(value) = value {
                let ty = binding.ty.as_deref().unwrap_or(UNDECLARED_BINDING_TYPE);
                names.push((binding.name.clone(), ty.to_string(), value));
            }
        }
        Self::fold_fields(&self.fields, &names)
    }

    fn fold_fields(
        fields: &[Option<(String, String)>],
        names: &[(String, String, i128)],
    ) -> Option<BTreeMap<String, i128>> {
        Some(
            fields
                .iter()
                .enumerate()
                .filter_map(|(index, field)| {
                    let (ty, value) = field.as_ref()?;
                    Some((index.to_string(), fold_at(names, Some(ty), value)?))
                })
                .collect(),
        )
    }

    fn binding_value(&self, binding: &Binding, names: &[(String, String, i128)]) -> Option<i128> {
        let value = fold_at(names, binding.ty.as_deref(), &binding.value)?;
        let (low, high) = self.binding_range;
        (binding.ty.is_some() || (low..=high).contains(&value)).then_some(value)
    }
}

/// `value` folded as the body of a free function taking `names` at their
/// values and returning `ty`, when it is an integer.
fn fold_at(names: &[(String, String, i128)], ty: Option<&str>, value: &str) -> Option<i128> {
    let parameters = names
        .iter()
        .map(|(name, ty, _)| format!("{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let returns = ty.map(|ty| format!(" -> {ty}")).unwrap_or_default();
    let text = format!("fn stored({parameters}){returns} {{\n    {value}\n}}\n");
    let arguments: Vec<i128> = names.iter().map(|(_, _, value)| *value).collect();
    match fold_function_value_within(&text, &arguments, None)? {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

/// The associated constructor fns of an owner's tuple-struct self type, by
/// name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ReceiverConstructors {
    self_type: String,
    constructors: BTreeMap<String, Constructor>,
    /// #22396: inherent fns that forward their sole argument to another
    /// constructor (`parse` -> `from_str`).
    delegates: BTreeMap<String, String>,
    /// #22396: the same type's constructors before the diff.
    before: Option<Box<Self>>,
}

impl ReceiverConstructors {
    /// [`Self::beside_owner`], with the constructors that the file had before
    /// `changed`: a receiver of the old version is built by the old ones.
    pub(in crate::analysis) fn across_change(
        source: &str,
        changed: Option<&crate::analysis::diff::ChangedFile>,
        owner: &FunctionSummary,
    ) -> Option<Self> {
        let mut constructors = Self::beside_owner(source, owner)?;
        constructors.before = changed
            .and_then(|changed| crate::analysis::diff::reconstruct_old_source(source, changed))
            .and_then(|old| Self::beside_owner(&old, owner))
            .map(Box::new);
        Some(constructors)
    }

    /// The constructors before the diff, where they are read.
    pub(super) fn before_change(&self) -> Option<&Self> {
        self.before.as_deref()
    }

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
        // Register trait `from_str` before delegation targets so inherent fns
        // such as `parse` can forward to it (#22396). `Self::from_str(s)` calls
        // an inherent `from_str` when there is one, and `s.parse()` the
        // trait's, so with both nothing is read through the trait.
        let inherent_from_str = functions.iter().any(|function| {
            function
                .name()
                .is_some_and(|name| name.text() == "from_str")
        });
        if !inherent_from_str
            && let Some(from_str) = from_str_function(root.syntax(), self_type, &field_types)
        {
            constructors.insert("from_str".to_string(), from_str);
        }
        let mut delegates = BTreeMap::new();
        for function in &functions {
            let Some(name) = function.name().map(|name| name.text().to_string()) else {
                continue;
            };
            if constructors.contains_key(&name) {
                continue;
            }
            if let Some(target) = delegation_target(function, self_type).or_else(|| {
                str_parse_delegation_target(function, self_type).filter(|_| !inherent_from_str)
            }) && constructors.contains_key(&target)
            {
                delegates.insert(name, target);
            }
        }
        if constructors.is_empty() {
            return None;
        }
        Some(Self {
            self_type: self_type.clone(),
            constructors,
            delegates,
            before: None,
        })
    }

    /// The receiver fields `call` builds when it is `Type::name(literal, ..)`
    /// naming one of these constructors, keyed by position as a tuple-struct
    /// literal's are. A field the fold does not read at these arguments is
    /// left out, so an owner that reads it stays unread. `None` for any
    /// other callee, a generic call, an argument count the constructor does
    /// not take or an argument the fold does not read.
    pub(super) fn fields_at(&self, call: &ast::CallExpr) -> Option<BTreeMap<String, i128>> {
        let ast::Expr::PathExpr(callee) = call.expr()? else {
            return None;
        };
        let path = callee.path()?;
        let segment = path.segment()?;
        if segment.generic_arg_list().is_some() || !path_names_type(&path, &self.self_type) {
            return None;
        }
        let name = segment.name_ref()?.text().to_string();
        let constructor = self.constructors.get(&name).or_else(|| {
            self.delegates
                .get(&name)
                .and_then(|target| self.constructors.get(target))
        })?;
        let arguments: Vec<_> = call.arg_list()?.args().collect();
        if arguments.len() == 1
            && let Some(key) = string_literal_text(&arguments[0])
        {
            return constructor.fields_at_string(&key);
        }
        let environment = BTreeMap::new();
        let arguments = arguments
            .into_iter()
            .map(|argument| fold_expression(&argument.syntax().text().to_string(), &environment))
            .collect::<Option<Vec<i128>>>()?;
        constructor.fields_at(&arguments)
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
/// plain `let name = value;` bindings. Any other statement (an item, a
/// `return`, a call, a `let` with a pattern, `mut` or `else`) leaves the fn
/// unread: it could change what the tail stores in a way this reading does
/// not follow.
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
    let bindings = body
        .statements()
        .map(|statement| {
            let ast::Stmt::LetStmt(binding) = statement else {
                return None;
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
            Some(Binding {
                name,
                ty,
                value: binding.initializer()?.syntax().text().to_string(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let tail = body.tail_expr()?;
    let tail = match tail {
        ast::Expr::CallExpr(call) => call,
        _ => ok_wrapped_tuple_call(&tail)?,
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
    let fields: Vec<Option<(String, String)>> = values
        .iter()
        .zip(field_types)
        .map(|(value, ty)| {
            FIELD_INTEGER_TYPES
                .contains(&ty.as_str())
                .then(|| (ty.clone(), value.syntax().text().to_string()))
        })
        .collect();
    let binding_range = parameters
        .iter()
        .map(|(_, ty)| ty)
        .chain(field_types)
        .filter_map(|ty| declared_integer_range(ty))
        .reduce(|(low, high), (other_low, other_high)| (low.max(other_low), high.min(other_high)))
        .unwrap_or(NARROWEST_FALLBACK_RANGE);
    Some(Constructor {
        parameters,
        bindings,
        fields,
        string_arms: None,
        binding_range,
    })
}

/// Whether `path` names `self_type` or `qualifier::self_type` (#22396).
fn path_names_type(path: &ast::Path, self_type: &str) -> bool {
    let segment = match path.segment() {
        Some(segment) if segment.name_ref().is_some() => segment,
        _ => return false,
    };
    if segment.generic_arg_list().is_some() {
        return false;
    }
    let Some(qualifier) = path.qualifier() else {
        return false;
    };
    let qualifier = qualifier.syntax().text().to_string();
    if qualifier.starts_with("crate::") || qualifier.starts_with("self::") {
        return false;
    }
    qualifier == self_type || qualifier.ends_with(&format!("::{self_type}"))
}

/// The text of a string literal argument, when it is exactly one.
fn string_literal_text(argument: &ast::Expr) -> Option<String> {
    let ast::Expr::Literal(literal) = argument else {
        return None;
    };
    let ast::LiteralKind::String(text) = literal.kind() else {
        return None;
    };
    text.value().ok().map(|text| text.into_owned())
}

/// An `Ok(Self(..))` / `Ok(Type(..))` tail around a tuple constructor.
fn ok_wrapped_tuple_call(expr: &ast::Expr) -> Option<ast::CallExpr> {
    let ast::Expr::CallExpr(outer) = expr else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = outer.expr()? else {
        return None;
    };
    let segment = callee.path()?.segment()?;
    if segment.generic_arg_list().is_some() || segment.syntax().text() != "Ok" {
        return None;
    }
    let mut args = outer.arg_list()?.args();
    let payload = args.next()?;
    if args.next().is_some() {
        return None;
    }
    if let Some(ast::Expr::CallExpr(inner)) = super::strip_parens(payload) {
        Some(inner)
    } else {
        None
    }
}

/// `fn from_str` on `impl FromStr for self_type`, read as string-keyed arms.
fn from_str_function(
    root: &SyntaxNode,
    self_type: &str,
    field_types: &[String],
) -> Option<Constructor> {
    let from_str = root.descendants().find_map(|node| {
        let imp = ast::Impl::cast(node)?;
        if !imp
            .trait_()
            .is_some_and(|path| path.syntax().text().to_string().contains("FromStr"))
        {
            return None;
        }
        if imp.self_ty()?.syntax().text().to_string().trim() != self_type {
            return None;
        }
        imp.assoc_item_list()?
            .assoc_items()
            .find_map(|item| match item {
                ast::AssocItem::Fn(function) => {
                    function.name().filter(|name| name.text() == "from_str")?;
                    Some(function)
                }
                _ => None,
            })
    })?;
    let param_list = from_str.param_list()?;
    if param_list.self_param().is_some()
        || from_str.generic_param_list().is_some()
        || from_str.attrs().next().is_some()
    {
        return None;
    }
    let parameters = param_list
        .params()
        .map(|param| {
            let name = plain_binding_name(&param.pat()?)?;
            Some((name, param.ty()?.syntax().text().to_string()))
        })
        .collect::<Option<Vec<_>>>()?;
    if parameters.len() != 1 {
        return None;
    }
    let (subject, _) = &parameters[0];
    let body = from_str.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let ast::Expr::MatchExpr(match_expr) = body.tail_expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(subject_path) = match_expr.expr()? else {
        return None;
    };
    let subject_segment = subject_path.path()?.segment()?;
    if subject_segment.syntax().text() != subject.as_str() {
        return None;
    }
    let mut string_arms = BTreeMap::new();
    let mut taken = std::collections::BTreeSet::new();
    let arm_list = match_expr.match_arm_list()?;
    for arm in arm_list.arms() {
        if arm.guard().is_some() {
            return None;
        }
        // The first arm that takes a text decides it. A pattern that is not
        // made of plain strings may take any text, so no later arm is read.
        let Some(keys) = string_patterns(&arm.pat()?) else {
            break;
        };
        let fields = ok_self_tuple_fields(&arm.expr()?, self_type, field_types);
        for key in keys {
            if taken.insert(key.clone())
                && let Some(fields) = &fields
            {
                string_arms.insert(key, fields.clone());
            }
        }
    }
    if string_arms.is_empty() {
        return None;
    }
    let binding_range = field_types
        .iter()
        .filter_map(|ty| declared_integer_range(ty))
        .reduce(|(low, high), (other_low, other_high)| (low.max(other_low), high.min(other_high)))
        .unwrap_or(NARROWEST_FALLBACK_RANGE);
    Some(Constructor {
        parameters,
        bindings: Vec::new(),
        fields: field_types
            .iter()
            .map(|ty| {
                FIELD_INTEGER_TYPES
                    .contains(&ty.as_str())
                    .then(|| (ty.clone(), "0".to_string()))
            })
            .collect(),
        string_arms: Some(string_arms),
        binding_range,
    })
}

/// The texts of a `match` arm that takes plain strings only: `"m"` or
/// `"m" | "medium"`.
fn string_patterns(pattern: &ast::Pat) -> Option<Vec<String>> {
    match pattern {
        ast::Pat::LiteralPat(literal) => {
            let text = literal.syntax().text().to_string();
            if !text.starts_with('"') {
                return None;
            }
            let text = crate::analysis::classify::rust_string_literals(&text)
                .into_iter()
                .next()?;
            Some(vec![text])
        }
        ast::Pat::OrPat(either) => {
            let each: Option<Vec<_>> = either.pats().map(|pat| string_patterns(&pat)).collect();
            each.map(|texts| texts.concat())
        }
        _ => None,
    }
}

/// Field expressions from `Ok(Self(..))` or `Ok(Type(..))`.
fn ok_self_tuple_fields(
    expr: &ast::Expr,
    self_type: &str,
    field_types: &[String],
) -> Option<Vec<Option<(String, String)>>> {
    let inner = ok_wrapped_tuple_call(expr)?;
    let ast::Expr::PathExpr(callee) = inner.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let segment = path.segment()?;
    let spelled = segment.syntax().text();
    if path.qualifier().is_some()
        || segment.generic_arg_list().is_some()
        || !(spelled == "Self" || spelled == self_type)
    {
        return None;
    }
    let values: Vec<ast::Expr> = inner.arg_list()?.args().collect();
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

/// A sole-parameter fn whose whole body is `Self::from_str(param)`.
fn delegation_target(function: &ast::Fn, self_type: &str) -> Option<String> {
    let param_list = function.param_list()?;
    if param_list.self_param().is_some()
        || function.generic_param_list().is_some()
        || function.attrs().next().is_some()
    {
        return None;
    }
    let parameters: Vec<String> = param_list
        .params()
        .filter_map(|param| plain_binding_name(&param.pat()?))
        .collect();
    if parameters.len() != 1 {
        return None;
    }
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let ast::Expr::CallExpr(call) = body.tail_expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let segment = path.segment()?;
    if segment.syntax().text() != "from_str" {
        return None;
    }
    match path
        .qualifier()
        .map(|qualifier| qualifier.syntax().text().to_string())
    {
        None => {}
        Some(qualifier) if qualifier == "Self" || qualifier == self_type => {}
        Some(qualifier) if qualifier.ends_with(&format!("::{self_type}")) => {}
        Some(_) => return None,
    }
    let mut args = call.arg_list()?.args();
    let argument = args.next()?;
    if args.next().is_some() {
        return None;
    }
    let ast::Expr::PathExpr(argument) = argument else {
        return None;
    };
    if argument.path()?.segment()?.syntax().text() == parameters[0].as_str() {
        Some("from_str".to_string())
    } else {
        None
    }
}

/// A sole-parameter fn whose whole body is `param.parse()` with a
/// `Result<Self, _>` or `Result<Type, _>` return type (#22396).
fn str_parse_delegation_target(function: &ast::Fn, self_type: &str) -> Option<String> {
    let param_list = function.param_list()?;
    if param_list.self_param().is_some()
        || function.generic_param_list().is_some()
        || function.attrs().next().is_some()
    {
        return None;
    }
    let parameters: Vec<String> = param_list
        .params()
        .filter_map(|param| plain_binding_name(&param.pat()?))
        .collect();
    if parameters.len() != 1 {
        return None;
    }
    let body = function.body()?;
    if body.statements().next().is_some() {
        return None;
    }
    let ast::Expr::MethodCallExpr(call) = body.tail_expr()? else {
        return None;
    };
    if call.name_ref()?.text() != "parse" {
        return None;
    }
    if call
        .arg_list()
        .is_some_and(|list| list.args().next().is_some())
    {
        return None;
    }
    let ast::Expr::PathExpr(receiver) = call.receiver()? else {
        return None;
    };
    if receiver.path()?.segment()?.syntax().text() != parameters[0].as_str() {
        return None;
    }
    let ret = function.ret_type()?.ty()?;
    let ret = ret.syntax().text().to_string().replace(' ', "");
    if !(ret.contains("Result<Self,") || ret.contains(&format!("Result<{self_type},"))) {
        return None;
    }
    Some("from_str".to_string())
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
