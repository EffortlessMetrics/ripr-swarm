//! A changed constructor argument in a function that builds and returns an
//! object, and the members of that object that never read it (#20390).
//!
//! `return User(name=name, role=role)` to `role="user"` changes one attribute
//! of the result. `build(..).label() == "Ann"` reads the result through
//! `label`, and a `label` that reads only `self.name` gives the same answer
//! before and after the edit. This module names the members that provably do
//! not read the changed attribute, for a plain class of the owner's module,
//! and tells whether an assertion reads the result through those alone.
//! Anything it cannot follow keeps the credit.

use super::bool_oracle::count_bindings;
use super::module_constants::visit_exprs_in_statements;
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod noticing;
use noticing::Members;

/// How the built class stores a constructor argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Build {
    /// Its own `__init__`.
    Init,
    /// `@dataclass`: one attribute for each annotated name.
    Dataclass,
    /// A pydantic `BaseModel`, which also checks the value's type.
    Model,
}

/// The attributes and methods of the object `owner` returns that cannot read
/// the constructor argument changed at `line`; empty when that is not known,
/// or when a test of the `run` (its functions and tests) may notice the edit.
pub(super) fn members_without_changed_argument(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    (old_line, new_line): (Option<&str>, &str),
    run: (&[PythonOwner], &[PythonTest]),
) -> Vec<String> {
    changed_argument_members(owner, source, line, (old_line, new_line))
        .filter(|members| {
            !members.unread.is_empty() && !noticing::a_test_may_notice(members, owner, run)
        })
        .map(|members| members.unread)
        .unwrap_or_default()
}

fn changed_argument_members(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    (old_line, new_line): (Option<&str>, &str),
) -> Option<Members> {
    let old_line = old_line?;
    if owner.owner_kind != Some(OwnerKind::Function)
        || !owner.decorators.is_empty()
        || !source.is_ascii()
        || !new_line.contains(['=', '(', ','])
        || !names_a_module_class(owner, source)
    {
        return None;
    }
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    // The file as it was, to pair each argument with its old value.
    let old_source: String = source
        .lines()
        .enumerate()
        .map(|(at, text)| if at + 1 == line { old_line } else { text })
        .flat_map(|text| [text, "\n"])
        .collect();
    let Mod::Module(old_module) = parse_module_result(&owner.file, &old_source).ok()? else {
        return None;
    };
    let call = returned_call(&module.body, owner, source, line)?;
    let old_call = returned_call(&old_module.body, owner, &old_source, line)?;
    let Expr::Name(class_name) = call.func.as_ref() else {
        return None;
    };
    if !matches!(old_call.func.as_ref(), Expr::Name(old) if old.id == class_name.id) {
        return None;
    }
    let class = module_class(&module.body, class_name.id.as_str())?;
    let (slot, old_value, new_value) = changed_argument((old_call, &old_source), (call, source))?;
    // A name the module does not bind raises, which every test notices.
    let bound = |name: &str| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name)
            || count_bindings(&module.body, name) == 1
    };
    if !cannot_fail(old_value, &|_| true) || !cannot_fail(new_value, &bound) {
        return None;
    }
    let build = class_build(&module.body, class)?;
    let attributes = stored_attributes(class, build, &slot, new_value)?;
    Some(unread_members(class, &attributes))
}

/// Whether the owner's text calls a class its module defines. It keeps the two
/// file parses away from every other changed line.
fn names_a_module_class(owner: &PythonOwner, source: &str) -> bool {
    source
        .lines()
        .filter_map(|text| text.strip_prefix("class "))
        .filter_map(|text| text.trim_start().split([':', '(', '[', ' ', '\t']).next())
        .any(|class| {
            source
                .lines()
                .take(owner.end_line)
                .skip(owner.start_line.saturating_sub(1))
                .any(|text| text.contains(class))
        })
}

/// The one `return <Class>(..)` call of the owner that spans `line`.
fn returned_call<'m>(
    body: &'m [Stmt],
    owner: &PythonOwner,
    source: &str,
    line: usize,
) -> Option<&'m ast::ExprCall> {
    let mut functions = body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function)
            if function.name.as_str() == owner.name
                && line_of(source, function.range.start().into()) <= line
                && line <= line_of(source, function.range.end().into()) =>
        {
            Some(function)
        }
        _ => None,
    });
    let function = functions.next()?;
    if functions.next().is_some() {
        return None;
    }
    let Some(Stmt::Return(ret)) = function.body.iter().find(|stmt| {
        line_of(source, stmt.range().start().into()) <= line
            && line <= line_of(source, stmt.range().end().into())
    }) else {
        return None;
    };
    let Some(Expr::Call(call)) = ret.value.as_deref() else {
        return None;
    };
    // The class name must be the module's, not a local of the owner.
    match call.func.as_ref() {
        Expr::Name(name)
            if count_bindings(&function.body, name.id.as_str()) == 0
                && !owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == name.id.as_str()) =>
        {
            Some(call)
        }
        _ => None,
    }
}

fn line_of(source: &str, offset: usize) -> usize {
    source.get(..offset).map_or(0, |text| {
        text.bytes().filter(|byte| *byte == b'\n').count() + 1
    })
}

/// The top-level class bound once in the module under this name, which no
/// other code of the module stores into or hands to a call that could.
fn module_class<'m>(body: &'m [Stmt], name: &str) -> Option<&'m ast::StmtClassDef> {
    let is_class = |expr: &Expr| matches!(expr, Expr::Name(found) if found.id.as_str() == name);
    let mut altered = false;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Attribute(attribute) => {
            altered |= attribute.ctx != ExprContext::Load && is_class(&attribute.value);
        }
        Expr::Call(call) => {
            altered |= call.args.iter().any(is_class)
                && !matches!(call.func.as_ref(), Expr::Name(function)
                    if matches!(function.id.as_str(), "isinstance" | "issubclass"));
        }
        _ => {}
    });
    if altered || count_bindings(body, name) != 1 {
        return None;
    }
    body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    })
}

/// Where the class receives an argument.
#[derive(PartialEq, Eq)]
enum Slot {
    Position(usize),
    Keyword(String),
}

/// The single argument that differs between the two calls. None for a spread,
/// an added or removed argument, or several changes.
fn changed_argument<'n>(
    (old, old_source): (&'n ast::ExprCall, &str),
    (new, new_source): (&'n ast::ExprCall, &str),
) -> Option<(Slot, &'n Expr, &'n Expr)> {
    if old.args.len() != new.args.len() || old.keywords.len() != new.keywords.len() {
        return None;
    }
    let differs = |a: &Expr, b: &Expr| {
        old_source.get(usize::from(a.range().start())..usize::from(a.range().end()))
            != new_source.get(usize::from(b.range().start())..usize::from(b.range().end()))
    };
    let mut changed = Vec::new();
    for (at, (a, b)) in old.args.iter().zip(&new.args).enumerate() {
        if matches!(a, Expr::Starred(_)) || matches!(b, Expr::Starred(_)) {
            return None;
        }
        if differs(a, b) {
            changed.push((Slot::Position(at), a, b));
        }
    }
    for (a, b) in old.keywords.iter().zip(&new.keywords) {
        let (Some(name), true) = (&b.arg, a.arg == b.arg) else {
            return None;
        };
        if differs(&a.value, &b.value) {
            changed.push((Slot::Keyword(name.to_string()), &a.value, &b.value));
        }
    }
    (changed.len() == 1).then(|| changed.pop()).flatten()
}

/// Whether evaluating the argument only reads bound names and literals, so the edit
/// cannot make the call raise or touch anything else.
fn cannot_fail(expr: &Expr, bound: &impl Fn(&str) -> bool) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::Name(name) => bound(name.id.as_str()),
        Expr::BoolOp(operation) => operation.values.iter().all(|part| cannot_fail(part, bound)),
        Expr::IfExp(choice) => [&choice.test, &choice.body, &choice.orelse]
            .into_iter()
            .all(|part| cannot_fail(part, bound)),
        Expr::List(list) => list.elts.iter().all(|part| cannot_fail(part, bound)),
        Expr::Tuple(tuple) => tuple.elts.iter().all(|part| cannot_fail(part, bound)),
        Expr::Dict(dict) => dict.keys.is_empty(),
        _ => false,
    }
}

/// How a plain class stores its arguments. None for a base, decorator or
/// class-level value that can run code when an attribute is read or written.
fn class_build(module: &[Stmt], class: &ast::StmtClassDef) -> Option<Build> {
    if !class.keywords.is_empty() {
        return None;
    }
    let imported = |name: &str, from: &str| {
        count_bindings(module, name) == 1
            && module.iter().any(|stmt| {
                matches!(stmt, Stmt::ImportFrom(import)
                if import.module.as_ref().is_some_and(|module| module.as_str() == from)
                    && import.names.iter().any(|alias| {
                        alias.name.as_str() == name && alias.asname.is_none()
                    }))
            })
    };
    let dataclass = |decorator: &Expr| {
        let target = match decorator {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        matches!(target, Expr::Name(name) if name.id.as_str() == "dataclass")
            && imported("dataclass", "dataclasses")
    };
    let has_init = class.body.iter().any(
        |stmt| matches!(stmt, Stmt::FunctionDef(function) if function.name.as_str() == "__init__"),
    );
    let build = match (class.bases.as_slice(), class.decorator_list.as_slice()) {
        ([], []) if has_init => Build::Init,
        ([], [decorator]) if !has_init && dataclass(decorator) => Build::Dataclass,
        ([Expr::Name(base)], [])
            if !has_init
                && base.id.as_str() == "BaseModel"
                && imported("BaseModel", "pydantic") =>
        {
            Build::Model
        }
        _ => return None,
    };
    class
        .body
        .iter()
        .all(|stmt| match stmt {
            Stmt::FunctionDef(function) => plain_method(function),
            Stmt::Assign(assign) => is_constant(&assign.value),
            Stmt::AnnAssign(assign) => assign.value.as_deref().is_none_or(is_constant),
            Stmt::Expr(expr) => is_constant(&expr.value),
            Stmt::Pass(_) => true,
            _ => false,
        })
        .then_some(build)
}

fn is_constant(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(_))
}

/// An ordinary method or a `@property`. A dunder other than `__init__` and
/// the text and equality ones can run on construction or attribute access.
fn plain_method(function: &ast::StmtFunctionDef) -> bool {
    let name = function.name.as_str();
    let decorated = match function.decorator_list.as_slice() {
        [] => true,
        [Expr::Name(decorator)] => decorator.id.as_str() == "property",
        _ => false,
    };
    let dunder = name.starts_with("__") && name.ends_with("__");
    decorated
        && (!dunder
            || matches!(
                name,
                "__init__" | "__repr__" | "__str__" | "__eq__" | "__hash__"
            ))
        && !name.starts_with("model_")
        && function
            .args
            .posonlyargs
            .iter()
            .chain(&function.args.args)
            .next()
            .is_some_and(|first| first.def.arg.as_str() == "self")
        && count_bindings(&function.body, "self") == 0
}

/// The attributes the changed argument is stored in, when storing it can
/// neither fail nor reach another attribute.
fn stored_attributes(
    class: &ast::StmtClassDef,
    build: Build,
    slot: &Slot,
    new_value: &Expr,
) -> Option<BTreeSet<String>> {
    if build == Build::Init {
        return init_attributes(class, slot);
    }
    let fields: Vec<(&str, &Expr)> = class
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::AnnAssign(field) => match field.target.as_ref() {
                Expr::Name(name) => Some((name.id.as_str(), field.annotation.as_ref())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let (name, annotation) = match slot {
        Slot::Keyword(name) => *fields.iter().find(|(field, _)| field == name)?,
        // A `ClassVar`, under any spelling, takes no argument, so a position
        // counts only among fields that surely take one.
        Slot::Position(at) if build == Build::Dataclass => {
            if !fields
                .iter()
                .take(at + 1)
                .all(|(_, kind)| is_data_type(kind))
            {
                return None;
            }
            *fields.get(*at)?
        }
        Slot::Position(_) => return None,
    };
    // A model refuses a value of another type, which every test that builds
    // one would notice.
    if build == Build::Model && !literal_fits(annotation, new_value) {
        return None;
    }
    Some(BTreeSet::from([name.to_string()]))
}

/// Whether an annotation is made of built-in data types alone.
fn is_data_type(annotation: &Expr) -> bool {
    match annotation {
        Expr::Name(name) => matches!(
            name.id.as_str(),
            "str" | "int" | "float" | "bool" | "bytes" | "list" | "dict" | "set" | "tuple"
        ),
        Expr::Subscript(container) => is_data_type(&container.value),
        Expr::BinOp(union) => is_data_type(&union.left),
        _ => false,
    }
}

fn literal_fits(annotation: &Expr, value: &Expr) -> bool {
    let (Expr::Name(annotation), Expr::Constant(value)) = (annotation, value) else {
        return false;
    };
    matches!(
        (annotation.id.as_str(), &value.value),
        ("str", Constant::Str(_)) | ("int", Constant::Int(_)) | ("bool", Constant::Bool(_))
    )
}

/// The attributes `__init__` stores the parameter in: each statement that
/// names it must be `self.<attribute> = <parameter>`, and no other statement
/// may read such an attribute back.
fn init_attributes(class: &ast::StmtClassDef, slot: &Slot) -> Option<BTreeSet<String>> {
    let init = method(class, "__init__")?;
    let args = &init.args;
    let mut parameters = args.posonlyargs.iter().chain(&args.args);
    let parameter = match slot {
        Slot::Position(at) => parameters.nth(at + 1)?.def.arg.as_str(),
        Slot::Keyword(name) => args
            .args
            .iter()
            .chain(&args.kwonlyargs)
            .map(|arg| arg.def.arg.as_str())
            .find(|arg| arg == name)?,
    };
    // `count_bindings` also counts `self.<parameter> = ..`, the store itself.
    let mut rebound = false;
    visit_exprs_in_statements(&init.body, &mut |expr| {
        rebound |= matches!(expr, Expr::Name(name)
            if name.id.as_str() == parameter && name.ctx != ExprContext::Load);
    });
    if rebound {
        return None;
    }
    let mut attributes = BTreeSet::new();
    let mut others = Vec::new();
    for stmt in &init.body {
        let stored = match stmt {
            Stmt::Assign(assign) if matches!(assign.value.as_ref(), Expr::Name(name) if name.id.as_str() == parameter) => {
                assign
                    .targets
                    .iter()
                    .map(self_attribute)
                    .collect::<Option<Vec<_>>>()
            }
            Stmt::AnnAssign(assign) if matches!(assign.value.as_deref(), Some(Expr::Name(name)) if name.id.as_str() == parameter) => {
                self_attribute(&assign.target).map(|attribute| vec![attribute])
            }
            _ => None,
        };
        match stored {
            Some(stored) => attributes.extend(stored.into_iter().map(str::to_string)),
            None => others.push(stmt.clone()),
        }
    }
    let uses = Uses::of(&others);
    (!attributes.is_empty()
        && !uses.opaque
        && !uses.names.contains(parameter)
        && uses.attributes.is_disjoint(&attributes)
        // A helper method may read the attribute, or fail on it.
        && uses.self_calls.is_empty())
    .then_some(attributes)
}

fn self_attribute(target: &Expr) -> Option<&str> {
    match target {
        Expr::Attribute(attribute) if is_self(&attribute.value) => Some(attribute.attr.as_str()),
        _ => None,
    }
}

fn is_self(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(name) if name.id.as_str() == "self")
}

fn method<'c>(class: &'c ast::StmtClassDef, name: &str) -> Option<&'c ast::StmtFunctionDef> {
    let mut found = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == name => Some(function),
        _ => None,
    });
    let function = found.next()?;
    found.next().is_none().then_some(function)
}

/// What a method body mentions.
#[derive(Default)]
struct Uses {
    /// Every name read or written.
    names: BTreeSet<String>,
    /// Every attribute name, on any object.
    attributes: BTreeSet<String>,
    /// `self.<name>` anywhere, which may be a method or a property.
    self_calls: BTreeSet<String>,
    /// The object reaches code this reader does not follow.
    opaque: bool,
}

impl Uses {
    fn of(body: &[Stmt]) -> Self {
        let mut uses = Self::default();
        let (mut self_names, mut self_bases) = (0usize, 0usize);
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(name) => {
                self_names += usize::from(name.id.as_str() == "self");
                uses.opaque |= matches!(
                    name.id.as_str(),
                    "super" | "locals" | "vars" | "eval" | "exec" | "globals" | "gc" | "inspect"
                );
                uses.names.insert(name.id.to_string());
            }
            Expr::Attribute(attribute) => {
                uses.opaque |= attribute.attr.as_str().starts_with("__");
                uses.attributes.insert(attribute.attr.to_string());
                if is_self(&attribute.value) {
                    self_bases += 1;
                    if attribute.ctx == ExprContext::Load {
                        uses.self_calls.insert(attribute.attr.to_string());
                    }
                }
            }
            _ => {}
        });
        // `self` passed on as a whole carries every attribute with it.
        uses.opaque |= self_names != self_bases;
        // A plain attribute read is no call; the caller drops those.
        uses
    }
}

/// The attributes and methods of the class whose reading cannot reach any of
/// `changed`.
fn unread_members(class: &ast::StmtClassDef, changed: &BTreeSet<String>) -> Members {
    let mut methods: BTreeMap<&str, Uses> = BTreeMap::new();
    for stmt in &class.body {
        if let Stmt::FunctionDef(function) = stmt {
            let uses = Uses::of(&function.body);
            if methods.insert(function.name.as_str(), uses).is_some() {
                return Members::default();
            }
        }
    }
    let mut reading: BTreeSet<&str> = methods
        .iter()
        .filter(|(_, uses)| uses.opaque || !uses.attributes.is_disjoint(changed))
        .map(|(name, _)| *name)
        .collect();
    loop {
        let more: Vec<&str> = methods
            .iter()
            .filter(|(name, uses)| {
                !reading.contains(*name)
                    && reading.iter().any(|read| uses.attributes.contains(*read))
            })
            .map(|(name, _)| *name)
            .collect();
        if more.is_empty() {
            break;
        }
        reading.extend(more);
    }
    let mut members: Vec<String> = methods
        .keys()
        .filter(|name| !name.starts_with("__") && !reading.contains(*name))
        .map(|name| name.to_string())
        .collect();
    let mut stored = BTreeSet::new();
    for stmt in &class.body {
        match stmt {
            Stmt::AnnAssign(field) => {
                if let Expr::Name(name) = field.target.as_ref() {
                    stored.insert(name.id.to_string());
                }
            }
            Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => {
                visit_exprs_in_statements(&function.body, &mut |expr| {
                    if let Expr::Attribute(attribute) = expr
                        && attribute.ctx == ExprContext::Store
                        && is_self(&attribute.value)
                    {
                        stored.insert(attribute.attr.to_string());
                    }
                });
            }
            _ => {}
        }
    }
    members.extend(
        stored
            .into_iter()
            .filter(|name| !changed.contains(name) && !methods.contains_key(name.as_str())),
    );
    let reading = reading
        .into_iter()
        .filter(|name| !name.starts_with("__"))
        .map(str::to_string)
        .chain(changed.iter().cloned())
        .collect();
    Members {
        unread: members,
        reading,
    }
}

/// Whether the assertion reads the owner's result, and only through
/// `members`: each owner call, or the local the test binds once to it, stands
/// as `<result>.<member>`.
pub(super) fn reads_only_members(
    text: &str,
    test: &PythonTest,
    callees: &[String],
    members: &[String],
) -> bool {
    if members.is_empty()
        || members
            .iter()
            .any(|member| test.constant_rebinding.assigns_attribute(member))
        || test.constant_rebinding.module_opaque
        || ["patch", "setattr", "__"]
            .iter()
            .any(|marker| test.body_text.contains(marker))
    {
        return false;
    }
    let Ok(Mod::Module(assertion)) = parse_module_result(Path::new("<assertion>"), text.trim())
    else {
        return false;
    };
    let body = dedented(&test.body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &body)
    else {
        return false;
    };
    let locals = result_locals(&module.body, callees, members);
    let reads = result_reads(&assertion.body, callees, &locals, members);
    reads.through_member > 0
        && reads.through_member == reads.results
        && reads.mentions == reads.calls
}

struct ResultReads {
    /// Owner calls, and mentions of a local bound to one.
    results: usize,
    /// The results read as `<result>.<member>`.
    through_member: usize,
    /// Mentions of the owner, called or not.
    mentions: usize,
    calls: usize,
}

/// How these statements read the owner's result, by call or by local.
fn result_reads(
    body: &[Stmt],
    callees: &[String],
    locals: &BTreeSet<String>,
    members: &[String],
) -> ResultReads {
    let is_result = |expr: &Expr| match expr {
        Expr::Name(name) => locals.contains(name.id.as_str()),
        Expr::Call(call) => is_callee(&call.func, callees),
        _ => false,
    };
    let (mut results, mut callee_mentions, mut owner_calls) = (0usize, 0usize, 0usize);
    let mut through_member = 0usize;
    visit_exprs_in_statements(body, &mut |expr| {
        results += usize::from(is_result(expr));
        callee_mentions += usize::from(is_callee(expr, callees));
        owner_calls += usize::from(matches!(expr, Expr::Call(_)) && is_result(expr));
        if let Expr::Attribute(attribute) = expr
            && attribute.ctx == ExprContext::Load
            && is_result(&attribute.value)
            && members
                .iter()
                .any(|member| member == attribute.attr.as_str())
        {
            through_member += 1;
        }
    });
    ResultReads {
        results,
        through_member,
        mentions: callee_mentions,
        calls: owner_calls,
    }
}

fn is_callee(expr: &Expr, callees: &[String]) -> bool {
    dotted(expr).is_some_and(|name| callees.contains(&name))
}

fn dotted(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            Some(format!("{}.{}", dotted(&attribute.value)?, attribute.attr))
        }
        _ => None,
    }
}

/// The locals bound once, to a bare owner call, that the test then only reads
/// attributes of: a method outside `members` could copy the changed value.
fn result_locals(body: &[Stmt], callees: &[String], members: &[String]) -> BTreeSet<String> {
    let mut bound = BTreeSet::new();
    collect_result_bindings(body, callees, &mut bound);
    bound.retain(|name| {
        let only = BTreeSet::from([name.clone()]);
        let (mut mentions, mut reads) = (0usize, 0usize);
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(found) if found.id.as_str() == name => mentions += 1,
            Expr::Attribute(attribute)
                if attribute.ctx == ExprContext::Load
                    && matches!(attribute.value.as_ref(), Expr::Name(base) if only.contains(base.id.as_str()))
                    && members.iter().any(|member| member == attribute.attr.as_str()) =>
            {
                reads += 1;
            }
            _ => {}
        });
        // The binding is the one other mention.
        count_bindings(body, name) == 1 && mentions == reads + 1
    });
    bound
}

fn collect_result_bindings(body: &[Stmt], callees: &[String], bound: &mut BTreeSet<String>) {
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(function) => {
                collect_result_bindings(&function.body, callees, bound);
            }
            Stmt::With(with) => collect_result_bindings(&with.body, callees, bound),
            Stmt::Assign(assign) => {
                if let ([Expr::Name(target)], Expr::Call(call)) =
                    (assign.targets.as_slice(), assign.value.as_ref())
                    && is_callee(&call.func, callees)
                {
                    bound.insert(target.id.to_string());
                }
            }
            _ => {}
        }
    }
}

fn dedented(text: &str) -> String {
    let indent = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .map_or(0, |line| line.len() - line.trim_start().len());
    text.lines()
        .map(|line| {
            if line.trim().is_empty() {
                line
            } else {
                line.get(indent..).unwrap_or(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
