//! Bare boolean assertions on a method of a provably constructed receiver
//! (#18687).
//!
//! `assert P("").is_dir()` and `p = P(""); assert not p.is_dir()` credit like a
//! bare function call, but only when the receiver is provably an instance of
//! the class that owns the method. That is the over-credit guard: a pytest
//! fixture, a parameter, an attribute or a factory result (`assert
//! tmp_path.is_dir()`) may be any type, so it never reaches a workspace
//! `Path.is_dir`. The receiver is one of
//!
//! - an inline constructor call `Cls(..)` of a bare class name, or
//! - a plain local whose only binding in the test function is one top-level
//!   `name = Cls(..)` before the assertion (no rebinding, loop, `with`, walrus,
//!   `del`, augmented assignment, nested scope, parameter, `__class__` write or
//!   attribute write on the local).
//!
//! Every constructor argument must be a literal (`str`, number, bool, `None`; no
//! `*args`/`**kwargs`): a fake or fixture argument could make the receiver's
//! attributes anything.
//!
//! `Cls` must be imported from the owner's module and resolve to one workspace
//! class that has exactly one such method owner, with no decorator, keyword
//! (metaclass), base other than none or `object`, `__new__` or
//! `__getattribute__`, and no replacement of the method anywhere in the owner
//! module (`X.m = ..`, `del X.m`, or any `setattr(`). The method is read by the
//! function rules (`-> bool`, or one `return` of a comparison, `not`, bool
//! literal, `and`/`or` of those, or a known-bool builtin); a string predicate
//! (`startswith`, `isdigit`, ..) on an operand rooted at `self` is not read in
//! a method, because `__init__` or a later write may set the attribute to any
//! type. The test file must not patch the class or the method. A dotted
//! constructor (`mod.Cls(..)`) is not resolved and stays smoke.
//!
//! Residual, not proven: a custom `__eq__` returning a non-bool in a compared
//! operand, a `-> bool` annotation that lies, and a custom string-like
//! `startswith` on a module global read by a plain function.

use super::super::oracles::is_literal_constructor_call;
use super::super::{
    PythonAssertion, PythonBareBoolCall, PythonBoolReceiver, PythonOwner, PythonTest,
};
use super::{
    builtins_kept, count_bindings, function_returns_bool, import_source_module_matches_owner,
    may_rebind_dynamically, may_walrus_bind, parse_module_result, related_test_relation,
};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::{collections::BTreeMap, path::Path, path::PathBuf};

/// Text in a test function that can change an object's class or its attributes
/// behind the construction the credit trusts.
const CLASS_REWRITE_MARKERS: [&str; 3] = ["__class__", "setattr(", "__dict__"];

/// Fill the constructor class of each `assert local.m(..)` whose local is bound
/// exactly once, at the test function's top level before the assertion
/// (#18687). Any other shape leaves the receiver unsettled and the assertion
/// smoke.
pub(in super::super) fn settle_method_receivers(
    assertions: &mut [PythonAssertion],
    body: &[Stmt],
    args: &ast::Arguments,
    function_range: TextRange,
    function_text: &str,
) {
    for assertion in assertions {
        let Some(range) = assertion.source_range else {
            continue;
        };
        let Some(call) = assertion.bare_bool_call.as_mut() else {
            continue;
        };
        let Some(receiver) = call.receiver.as_mut() else {
            continue;
        };
        let Some(local) = receiver.local.clone() else {
            continue;
        };
        if let Some(class) = constructed_once(
            &local,
            range.start(),
            body,
            args,
            function_range,
            function_text,
        ) {
            receiver.class = class;
            receiver.settled = true;
        }
    }
}

/// The bare class name `local` is constructed from, when `local` has exactly
/// one binding in the function: a top-level `local = Cls(..)` that ends before
/// `assert_start`. Assertion ranges are relative to the function's own text, so
/// the statement range is rebased onto `function_range`.
fn constructed_once(
    local: &str,
    assert_start: TextSize,
    body: &[Stmt],
    args: &ast::Arguments,
    function_range: TextRange,
    function_text: &str,
) -> Option<String> {
    if may_walrus_bind(function_text, local)
        || CLASS_REWRITE_MARKERS
            .iter()
            .any(|marker| function_text.contains(marker))
        || is_parameter(args, local)
        || count_bindings(body, local) != 1
        || writes_attribute(body, &|attribute| {
            attribute_root(&attribute.value) == Some(local)
        })
    {
        return None;
    }
    body.iter().find_map(|stmt| {
        let Stmt::Assign(assign) = stmt else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        let Expr::Call(call) = assign.value.as_ref() else {
            return None;
        };
        let Expr::Name(class) = call.func.as_ref() else {
            return None;
        };
        if !is_literal_constructor_call(call) {
            return None;
        }
        (target.id.as_str() == local
            && assign.range().end() - function_range.start() <= assert_start)
            .then(|| class.id.to_string())
    })
}

fn is_parameter(args: &ast::Arguments, name: &str) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == name)
}

/// Whether the settled method assertion resolves to one class method that
/// provably returns a `bool` and the test file keeps the class and method.
pub(super) fn credits_method_call<'a, 'o>(
    test: &PythonTest,
    owners: impl Iterator<Item = &'o PythonOwner>,
    call: &PythonBareBoolCall,
    receiver: &PythonBoolReceiver,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
    parsed: &mut BTreeMap<PathBuf, Option<(Mod, &'a str)>>,
    kept: &mut BTreeMap<(PathBuf, String, String), bool>,
) -> bool {
    let Some((owner, class_name)) = unique_method_owner(test, owners, call, receiver) else {
        return false;
    };
    let keeps = *kept
        .entry((
            test.file.clone(),
            format!("method:{}", receiver.class),
            format!("{class_name}.{}", owner.name),
        ))
        .or_insert_with(|| {
            read_source(&test.file).is_some_and(|source| {
                test_keeps_class(
                    source,
                    &test.file,
                    &receiver.class,
                    &class_name,
                    &owner.name,
                )
            })
        });
    if !keeps {
        return false;
    }
    let module = parsed.entry(owner.file.clone()).or_insert_with(|| {
        let source = read_source(&owner.file)?;
        let module = parse_module_result(&owner.file, source).ok()?;
        Some((module, source))
    });
    matches!(module, Some((Mod::Module(module), source))
        if method_returns_bool(&module.body, source, owner, &class_name, &call.bool_arguments))
}

/// The one method owner `Cls.m` the test's receiver class and call name reach,
/// with the class's own name (an import alias is resolved).
fn unique_method_owner<'o>(
    test: &PythonTest,
    owners: impl Iterator<Item = &'o PythonOwner>,
    call: &PythonBareBoolCall,
    receiver: &PythonBoolReceiver,
) -> Option<(&'o PythonOwner, String)> {
    let import = test
        .imports
        .iter()
        .find(|import| import.alias == receiver.class);
    let class_name = import.map_or(receiver.class.as_str(), |import| import.imported.as_str());
    let mut matching = owners
        .filter(|owner| {
            owner.owner_kind == Some(OwnerKind::Method)
                && owner.name == call.callee
                && owner.class_path == class_name
        })
        .filter(|owner| related_test_relation(test, owner).is_some())
        // The class comes from the owner's own module: an import must name it.
        // A class defined in the test's own file is never an owner there.
        .filter(|owner| {
            import
                .is_some_and(|import| import_source_module_matches_owner(import, owner, &test.file))
        });
    let owner = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some((owner, class_name.to_string()))
}

/// Whether the test file keeps the receiver's class bound to the one import (or
/// import that brought it in and neither patches nor rebinds the class or
/// the method. A file that does not parse is not trusted.
fn test_keeps_class(
    source: &str,
    path: &Path,
    alias: &str,
    class_name: &str,
    method: &str,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return false;
    };
    !may_rebind_dynamically(source, &[alias, class_name, method], &module.body)
        && count_bindings(&module.body, alias) == 1
        // `Cls.m = fake` or any other binding of the method name in the file.
        && count_bindings(&module.body, method) == 0
}

/// Whether the owner's class method provably returns a `bool`: one top-level
/// class of that name, no decorator or construction hook, one undecorated
/// definition of the method that nothing else in the class body rebinds.
fn method_returns_bool(
    module: &[Stmt],
    source: &str,
    owner: &PythonOwner,
    class_name: &str,
    bool_arguments: &[Option<bool>],
) -> bool {
    if !owner.decorators.is_empty()
        || may_rebind_dynamically(source, &[owner.name.as_str(), class_name], module)
        || count_bindings(module, class_name) != 1
        // `X.m = ..` / `del X.m` anywhere (any receiver, any nesting) or a
        // `setattr(` call replaces the method after the class body ran.
        || source.contains("setattr(")
        || writes_attribute(module, &|attribute| attribute.attr.as_str() == owner.name)
    {
        return false;
    }
    let mut classes = module.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    });
    let (Some(class), None) = (classes.next(), classes.next()) else {
        return false;
    };
    if !class.decorator_list.is_empty()
        || !class.keywords.is_empty()
        // A base's `__new__` or metaclass can swap the instance: only no base
        // or `object` is read.
        || !class.bases.iter().all(|base| {
            matches!(base, Expr::Name(name) if name.id.as_str() == "object")
        })
        || class.bases.len() > 1
        || ["__new__", "__getattribute__", "__class__"]
            .iter()
            .any(|hook| count_bindings(&class.body, hook) != 0)
        || count_bindings(&class.body, &owner.name) != 1
    {
        return false;
    }
    let mut definitions = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let (Some(function), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    function_returns_bool(
        function,
        source,
        bool_arguments,
        builtins_kept(module),
        true,
    )
}

/// The name an attribute or subscript path starts from (`p` in `p.a.b[0]`).
fn attribute_root(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => attribute_root(attribute.value.as_ref()),
        Expr::Subscript(subscript) => attribute_root(subscript.value.as_ref()),
        _ => None,
    }
}

/// Whether any statement at any depth (`if`, `try`, `with`, loops, `match`,
/// function and class bodies) assigns, augments, annotates, deletes or loops
/// into an attribute target that `hit` accepts. Tuple, list, starred and
/// subscript targets are followed to their attributes.
fn writes_attribute(body: &[Stmt], hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    body.iter().any(|stmt| stmt_writes_attribute(stmt, hit))
}

fn stmt_writes_attribute(stmt: &Stmt, hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    let target = |target: &Expr| target_writes_attribute(target, hit);
    let nested = |body: &[Stmt]| writes_attribute(body, hit);
    match stmt {
        Stmt::Assign(assign) => assign.targets.iter().any(target),
        Stmt::AugAssign(assign) => target(&assign.target),
        Stmt::AnnAssign(assign) => target(&assign.target),
        Stmt::Delete(delete) => delete.targets.iter().any(target),
        Stmt::FunctionDef(function) => nested(&function.body),
        Stmt::AsyncFunctionDef(function) => nested(&function.body),
        Stmt::ClassDef(class) => nested(&class.body),
        Stmt::For(stmt) => target(&stmt.target) || nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::AsyncFor(stmt) => target(&stmt.target) || nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::While(stmt) => nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::If(stmt) => nested(&stmt.body) || nested(&stmt.orelse),
        Stmt::With(stmt) => {
            stmt.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || nested(&stmt.body)
        }
        Stmt::AsyncWith(stmt) => {
            stmt.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || nested(&stmt.body)
        }
        Stmt::Try(stmt) => try_writes_attribute(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            hit,
        ),
        Stmt::TryStar(stmt) => try_writes_attribute(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            hit,
        ),
        Stmt::Match(stmt) => stmt.cases.iter().any(|case| nested(&case.body)),
        _ => false,
    }
}

fn try_writes_attribute(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    hit: &dyn Fn(&ast::ExprAttribute) -> bool,
) -> bool {
    writes_attribute(body, hit)
        || writes_attribute(orelse, hit)
        || writes_attribute(finalbody, hit)
        || handlers.iter().any(|handler| {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            writes_attribute(&handler.body, hit)
        })
}

fn target_writes_attribute(target: &Expr, hit: &dyn Fn(&ast::ExprAttribute) -> bool) -> bool {
    match target {
        Expr::Attribute(attribute) => hit(attribute),
        Expr::Subscript(subscript) => target_writes_attribute(subscript.value.as_ref(), hit),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|elt| target_writes_attribute(elt, hit)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|elt| target_writes_attribute(elt, hit)),
        Expr::Starred(starred) => target_writes_attribute(starred.value.as_ref(), hit),
        _ => false,
    }
}
