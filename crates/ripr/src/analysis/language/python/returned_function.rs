//! Decorators of the workspace that hand the function back (#21266).
//!
//! `def pass_environment(f): f.jinja_pass_arg = ENVIRONMENT; return f` marks
//! the function and returns it, so a call of the decorated name runs the body
//! as written. So does a decorator that puts the function in a table, and one
//! whose wrapper forwards the call unchanged (`forwarding_decorator.rs`),
//! which that module reads in the owner's own file only.
//!
//! The recognizer is closed. The owner's file binds the bare name once, by an
//! import or by the definition itself, in any scope; one module of the
//! workspace has the imported name, and defines the function once at its top
//! level without a decorator. Its body may only set attributes of the
//! function, other than the double-underscore ones that hold its code and its
//! defaults, store it in a table or a list, and return it. No other code of the
//! workspace may act on an attribute it sets (#21932). Nothing else in the
//! file may bind the name of the decorated function.

use super::forwarding_decorator::{decorated_by_call, forwarding_definition_in};
use super::library_decorators::LibraryUse;
use super::module_constants::{
    ModuleBindingFacts, mentions_identifier, visit_exprs_in_statements, visit_statements,
};
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use super::static_limits::is_simple_python_identifier;
use super::{PythonOwner, normalized_path};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A decorator that hands the function back.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ReturningDecorator {
    pub(super) name: String,
    /// It also puts the function in a table or a list, which can hand it out,
    /// or a library runs it on its own.
    pub(super) stores: bool,
}

/// Fills `returned_by_decorators` for the owners of `file`, with the
/// decorators of the workspace and those of Django and Celery that leave a
/// direct call as written (`library_decorators.rs`). `library` is read once for
/// all changed files, and only when some decorator asks for it.
pub(super) fn mark_returned_functions<'a>(
    owners: &mut [PythonOwner],
    file: &Path,
    sources: &'a HashMap<PathBuf, String>,
    may_rebind: &dyn Fn(&Path, &str) -> bool,
    library: &std::cell::OnceCell<LibraryUse<'a>>,
) {
    if !owners
        .iter()
        .any(|owner| owner.file == file && !owner.decorators.is_empty())
    {
        return;
    }
    let module = sources.get(file).and_then(|source| {
        let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
            return None;
        };
        let facts = ModuleBindingFacts::of(source, &module.body);
        Some((module.body, facts))
    });
    let mut read: BTreeMap<String, Option<ReturningDecorator>> = BTreeMap::new();
    // A function that a later one of its name replaces answers no call.
    let mut definitions: BTreeMap<(String, String), usize> = BTreeMap::new();
    for owner in owners.iter().filter(|owner| owner.file == file) {
        let name = (owner.class_path.clone(), owner.qualified_name.clone());
        *definitions.entry(name).or_default() += 1;
    }
    for owner in owners.iter_mut().filter(|owner| owner.file == file) {
        let name = (owner.class_path.clone(), owner.qualified_name.clone());
        if definitions.get(&name) != Some(&1) {
            continue;
        }
        let decorators: Vec<ReturningDecorator> = owner
            .decorators
            .iter()
            .filter_map(|decorator| {
                read.entry(decorator.clone())
                    .or_insert_with(|| {
                        hands_function_back(decorator, file, sources, may_rebind).map(|stores| {
                            ReturningDecorator {
                                name: decorator.clone(),
                                stores,
                            }
                        })
                    })
                    .clone()
                    .or_else(|| {
                        let (body, facts) = module.as_ref()?;
                        let module = super::library_decorators::OwnerModule {
                            file,
                            body,
                            facts,
                            sources,
                            library: library.get_or_init(|| LibraryUse::of(sources)),
                        };
                        // The library keeps the function too: it runs a queued
                        // task or a signal without a call in the source.
                        super::library_decorators::leaves_calls_unchanged(decorator, owner, &module)
                            .then(|| ReturningDecorator {
                                name: decorator.clone(),
                                stores: true,
                            })
                    })
            })
            .collect();
        if decorators.is_empty() {
            continue;
        }
        let Some((body, facts)) = &module else {
            return;
        };
        if definition_stays_bound(owner, body, facts) {
            owner.returned_by_decorators = decorators;
        }
    }
}

/// Whether nothing in the file binds the owner's name beside its definition. A
/// later `f = trace(f)`, an import of `f` or a second `def` under `if` leaves
/// calls of `f` with another function.
fn definition_stays_bound(
    owner: &PythonOwner,
    statements: &[Stmt],
    facts: &ModuleBindingFacts,
) -> bool {
    let mut path = owner.qualified_name.split('.');
    let Some(leading) = path.next() else {
        return false;
    };
    if !facts.bound_once(leading) {
        return false;
    }
    let mut body = statements;
    let mut enclosing = leading;
    for name in path {
        let Some(class) = body.iter().find_map(|statement| match statement {
            Stmt::ClassDef(class) if class.name.as_str() == enclosing => Some(class),
            _ => None,
        }) else {
            return false;
        };
        body = class.body.as_slice();
        if bindings_in_any_scope(body, name) != 1 || facts.may_assign_attribute(name) {
            return false;
        }
        enclosing = name;
    }
    true
}

/// `None` when the decorator may replace the function, else whether it stores
/// the function in a table or a list.
fn hands_function_back(
    decorator: &str,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    may_rebind: &dyn Fn(&Path, &str) -> bool,
) -> Option<bool> {
    let source = sources.get(file)?;
    // `@mark(1)` runs the decorator on another argument.
    if !is_simple_python_identifier(decorator) || decorated_by_call(source, decorator) {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    // An import that does not run at the top level may not be the one a
    // decorator sees.
    if bindings_in_any_scope(&module.body, decorator) != 1
        || !ModuleBindingFacts::of(source, &module.body).bound_once(decorator)
    {
        return None;
    }
    for statement in &module.body {
        match statement {
            Stmt::FunctionDef(function) if function.name.as_str() == decorator => {
                return (returns_its_argument(function, &collections(&module.body, source))
                    && !may_rebind(file, decorator)
                    && !marks_are_acted_on(function, file, source, sources))
                .then(|| stores_its_argument(function));
            }
            Stmt::ImportFrom(import) => {
                let Some(alias) = import.names.iter().find(|alias| {
                    alias.asname.as_ref().unwrap_or(&alias.name).as_str() == decorator
                }) else {
                    continue;
                };
                let name = alias.name.as_str();
                let (home, source) = defining_module(import, file, sources)?;
                return defines_returning_decorator(name, home, source, sources)
                    .filter(|_| !may_rebind(home, name));
            }
            _ => {}
        }
    }
    None
}

/// The source of the one workspace module that `import` names.
pub(super) fn defining_module<'a>(
    import: &ast::StmtImportFrom,
    file: &Path,
    sources: &'a HashMap<PathBuf, String>,
) -> Option<(&'a Path, &'a str)> {
    let module = import.module.as_ref().map(|module| module.to_string());
    let level = import.level.map_or(0, |level| level.to_usize());
    let mut found = if level == 0 {
        let module = module?;
        sources
            .iter()
            .filter(|(path, _)| owner_module_paths(path).contains(&module))
            .collect::<Vec<_>>()
    } else {
        let mut directory = file;
        for _ in 0..level {
            directory = directory.parent()?;
        }
        let target = module?
            .split('.')
            .fold(directory.to_path_buf(), |path, part| path.join(part));
        let names = [
            normalized_path(&target.with_extension("py")),
            normalized_path(&target.join("__init__.py")),
        ];
        sources
            .iter()
            .filter(|(path, _)| names.contains(&normalized_path(path)))
            .collect()
    };
    match (found.pop(), found.pop()) {
        (Some((path, source)), None) => Some((path.as_path(), source.as_str())),
        _ => None,
    }
}

/// Ways to put another function in the place of a marked one.
const REPLACING_WORDS: [&str; 5] = [
    "setattr",
    "wraps",
    "__init_subclass__",
    "__getattribute__",
    "__new__",
];

/// Whether code beside the decorator may read an attribute it sets, and wrap
/// the function for it (#21932): a base class whose `__init_subclass__` rounds
/// the result of every method marked `_rounded`. Any mention in another file
/// counts; in the decorator's own file one counts beside a word that replaces
/// functions.
fn marks_are_acted_on(
    decorator: &ast::StmtFunctionDef,
    home: &Path,
    source: &str,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let marks: Vec<&str> = decorator
        .body
        .iter()
        .filter_map(|statement| match statement {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Attribute(attribute)] => Some(attribute.attr.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    if marks.is_empty() {
        return false;
    }
    let range = decorator.range();
    let beside = [
        source.get(..usize::from(range.start())),
        source.get(usize::from(range.end())..),
    ];
    let mentioned = |text: &str| marks.iter().any(|mark| mentions_identifier(text, mark));
    let replaces = |text: &str| {
        REPLACING_WORDS
            .iter()
            .any(|word| mentions_identifier(text, word))
    };
    (beside.iter().flatten().any(|text| mentioned(text))
        && beside.iter().flatten().any(|text| replaces(text)))
        || sources
            .iter()
            .any(|(path, text)| path != home && mentioned(text))
}

/// The answer of [`hands_function_back`] for a function another module defines.
fn defines_returning_decorator(
    name: &str,
    home: &Path,
    source: &str,
    sources: &HashMap<PathBuf, String>,
) -> Option<bool> {
    // A module without the definition may still hand a typing marker on.
    if !source.contains(&format!("def {name}(")) && !source.contains("typing") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(home, source) else {
        return None;
    };
    if super::typing_marker_reexport::hands_on_typing_marker(
        name,
        source,
        &module.body,
        bindings_in_any_scope(&module.body, name),
        sources.keys(),
    ) {
        return Some(false);
    }
    if !ModuleBindingFacts::of(source, &module.body).bound_once(name) {
        return None;
    }
    let collections = collections(&module.body, source);
    let returning = module.body.iter().find_map(|statement| match statement {
        Stmt::FunctionDef(function)
            if function.name.as_str() == name && returns_its_argument(function, &collections) =>
        {
            Some(function)
        }
        _ => None,
    });
    match returning {
        Some(function) => (!marks_are_acted_on(function, home, source, sources))
            .then(|| stores_its_argument(function)),
        None => forwarding_definition_in(name, source).then_some(false),
    }
}

/// Whether a statement of the decorator puts the function, or its name, in a
/// table or a list.
fn stores_its_argument(definition: &ast::StmtFunctionDef) -> bool {
    definition.body.iter().any(|statement| match statement {
        Stmt::Expr(expression) => matches!(expression.value.as_ref(), Expr::Call(_)),
        Stmt::Assign(assign) => matches!(assign.targets.as_slice(), [Expr::Subscript(_)]),
        _ => false,
    })
}

/// How often any scope of the file binds `name`. A class body or an enclosing
/// function that binds it gives its methods another decorator.
fn bindings_in_any_scope(statements: &[Stmt], name: &str) -> usize {
    let mut count = 0;
    let parameters = |arguments: &ast::Arguments| {
        arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .chain(&arguments.kwonlyargs)
            .map(|argument| argument.def.arg.as_str())
            .chain(
                arguments
                    .vararg
                    .iter()
                    .map(|argument| argument.arg.as_str()),
            )
            .chain(arguments.kwarg.iter().map(|argument| argument.arg.as_str()))
            .filter(|argument| *argument == name)
            .count()
    };
    let aliases = |names: &[ast::Alias]| {
        names
            .iter()
            .filter(|alias| {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                bound == "*" || bound.split('.').next() == Some(name)
            })
            .count()
    };
    visit_statements(statements, &mut |statement| {
        count += match statement {
            Stmt::FunctionDef(function) => {
                usize::from(function.name.as_str() == name) + parameters(&function.args)
            }
            Stmt::AsyncFunctionDef(function) => {
                usize::from(function.name.as_str() == name) + parameters(&function.args)
            }
            Stmt::ClassDef(class) => usize::from(class.name.as_str() == name),
            Stmt::Import(import) => aliases(&import.names),
            Stmt::ImportFrom(import) => aliases(&import.names),
            // A capture pattern can bind any name.
            Stmt::Match(_) => 1,
            _ => 0,
        };
    });
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Name(node) = expr
            && node.id.as_str() == name
            && node.ctx != ExprContext::Load
        {
            count += 1;
        }
    });
    count
}

/// Names the module binds once, to a builtin collection. Storing a function in
/// one runs no code of the workspace.
fn collections(statements: &[Stmt], source: &str) -> Vec<String> {
    let facts = ModuleBindingFacts::of(source, statements);
    let is_collection = |value: &Expr| match value {
        Expr::List(_) | Expr::Dict(_) | Expr::Set(_) => true,
        Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(name)
            if matches!(name.id.as_str(), "dict" | "list" | "set") && facts.unbound(&name.id)),
        _ => false,
    };
    statements
        .iter()
        .filter_map(|statement| {
            let (target, value) = match statement {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, assign.value.as_ref()),
                    _ => return None,
                },
                Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
                _ => return None,
            };
            match target {
                Expr::Name(name) if is_collection(value) && facts.bound_once(&name.id) => {
                    Some(name.id.to_string())
                }
                _ => None,
            }
        })
        .collect()
}

/// `def mark(f): <marks>; return f`.
fn returns_its_argument(definition: &ast::StmtFunctionDef, collections: &[String]) -> bool {
    let arguments = &definition.args;
    let [parameter] = arguments.args.as_slice() else {
        return false;
    };
    if !definition.decorator_list.is_empty()
        || !arguments.posonlyargs.is_empty()
        || !arguments.kwonlyargs.is_empty()
        || arguments.vararg.is_some()
        || arguments.kwarg.is_some()
        || parameter.default.is_some()
    {
        return false;
    }
    let function = parameter.def.arg.as_str();
    let is_function =
        |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == function);
    let is_collection = |expr: &Expr| {
        matches!(expr, Expr::Name(name)
            if name.id.as_str() != function
                && collections.iter().any(|known| known == name.id.as_str()))
    };
    let Some((Stmt::Return(returned), marks)) = definition.body.split_last() else {
        return false;
    };
    returned.value.as_deref().is_some_and(is_function)
        && marks.iter().all(|statement| match statement {
            Stmt::Expr(expression) => match expression.value.as_ref() {
                Expr::Constant(_) => true,
                // `REGISTRY.append(f)`, `internal_code.add(f.__code__)`.
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Attribute(method)
                        if matches!(method.attr.as_str(), "append" | "add")
                            && is_collection(&method.value))
                        && call.keywords.is_empty()
                        && matches!(call.args.as_slice(), [only]
                            if is_function(only) || reads_function_name(only, function))
                }
                _ => false,
            },
            Stmt::Assign(assign) => {
                let [target] = assign.targets.as_slice() else {
                    return false;
                };
                match target {
                    // `f.jinja_pass_arg = ENVIRONMENT`
                    Expr::Attribute(attribute) => {
                        is_function(&attribute.value)
                            && !attribute.attr.starts_with("__")
                            && is_plain_value(&assign.value)
                    }
                    // `REGISTRY[f.__name__] = f`
                    Expr::Subscript(table) => {
                        is_collection(&table.value)
                            && (is_plain_value(&table.slice)
                                || reads_function_name(&table.slice, function))
                            && is_function(&assign.value)
                    }
                    _ => false,
                }
            }
            _ => false,
        })
}

/// `f.__name__`, `f.__qualname__` or `f.__code__`.
fn reads_function_name(expr: &Expr, function: &str) -> bool {
    matches!(expr, Expr::Attribute(attribute)
        if matches!(attribute.attr.as_str(), "__name__" | "__qualname__" | "__code__")
            && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == function))
}

/// A constant, a name or a dotted name: evaluating it calls nothing.
fn is_plain_value(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::Attribute(attribute) => is_plain_value(&attribute.value),
        _ => false,
    }
}
