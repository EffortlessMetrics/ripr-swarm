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
//!   `del`, augmented assignment, nested scope, parameter or `__class__` write).
//!
//! `Cls` must resolve to one workspace class (imported from the owner's module
//! or defined in the test's own file) that has exactly one such method owner,
//! with no decorator, metaclass keyword, `__new__` or `__getattribute__`.
//! The method is read by the function rules (`-> bool`, or one `return` of a
//! comparison, `not`, bool literal, `and`/`or` of those, or a known-bool
//! builtin) and the test file must not patch the class or the method.
//! A dotted constructor (`mod.Cls(..)`) is not resolved and stays smoke.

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
        // The class comes from the owner's own module: an import must name it,
        // a bare class name must be defined in the test's own file.
        .filter(|owner| match import {
            Some(import) => import_source_module_matches_owner(import, owner, &test.file),
            None => owner.file == test.file,
        });
    let owner = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some((owner, class_name.to_string()))
}

/// Whether the test file keeps the receiver's class bound to the one import (or
/// definition) that brought it in and neither patches nor rebinds the class or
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
