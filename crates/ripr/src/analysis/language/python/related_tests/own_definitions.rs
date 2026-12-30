//! Which functions of a file named like a test do their own work (#20405).
//!
//! `pkg/ends_in_test.py` and `tests/helpers.py` are both named like a test. A
//! function there that shares the owner's name rules the owner out for a test
//! that imports it only when it cannot hand the call on: a helper
//! `def quote(total): return Client().post("/quote", total)` runs the owner
//! `quote` although nothing in it spells that name.
//!
//! So a function counts only when everything it uses can be read here: its own
//! names, builtins that compute, standard library modules that start no other
//! code, and definitions of the same file for which the same holds. It may not
//! call a parameter, nor a method of one other than a text or collection
//! method. Anything else is unknown and rules nothing out.
//!
//! A statement of the module can also change what a name does: after
//! `K.go = staticmethod(base)` a function that calls `K.go(x)` runs `base`.
//! When such a statement reads anything unknown, everything it could change
//! is unknown too ([`Effect`]).
//!
//! What such a function is handed may still run the owner, so the test must
//! have no workspace object to hand it, and nothing around the test may
//! replace a name of the file ([`reads_no_workspace_object`]).

use super::super::admission::INERT_BUILTINS;
use super::super::module_constants::{visit_statement_exprs, visit_statements, walk_expr};
use super::super::module_parse::parse_module_shared;
use super::super::static_limits::test_has_mocked_module;
use super::{PythonOwner, PythonTest, is_free_function};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// Standard library modules whose functions run no code of the workspace.
/// `subprocess`, `importlib`, `runpy`, `functools`, `itertools`, `urllib` and
/// the like are deliberately absent.
const SELF_CONTAINED_MODULES: &[&str] = &[
    "__future__",
    "abc",
    "argparse",
    "ast",
    "base64",
    "bisect",
    "calendar",
    "collections",
    "contextlib",
    "copy",
    "csv",
    "dataclasses",
    "datetime",
    "decimal",
    "enum",
    "fractions",
    "glob",
    "hashlib",
    "heapq",
    "io",
    "json",
    "math",
    "os",
    "pathlib",
    "random",
    "re",
    "shutil",
    "statistics",
    "string",
    "sys",
    "tempfile",
    "textwrap",
    "time",
    "types",
    "typing",
    "unicodedata",
    "uuid",
];

/// Methods of text and collections. `get`, `format`, `count` and other names
/// a client or an application may use too are absent.
const VALUE_METHODS: &[&str] = &[
    "append",
    "endswith",
    "extend",
    "items",
    "join",
    "keys",
    "lower",
    "lstrip",
    "rsplit",
    "rstrip",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "upper",
    "values",
];

/// The functions of `functions` (free functions of files named like a test)
/// that share a name with one of `owners` and do their own work. `source`
/// gives the text of a file. Each file is read once.
pub(in crate::analysis::language::python) fn own_definitions<'s>(
    mut functions: Vec<PythonOwner>,
    owners: &[PythonOwner],
    source: impl Fn(&Path) -> Option<&'s str>,
) -> Vec<PythonOwner> {
    let names: BTreeSet<&str> = owners
        .iter()
        .filter(|owner| is_free_function(owner))
        .map(|owner| owner.name.as_str())
        .collect();
    let mut files: BTreeMap<PathBuf, Option<FileDefinitions>> = BTreeMap::new();
    functions.retain(|function| {
        is_free_function(function)
            && names.contains(function.name.as_str())
            && files
                .entry(function.file.clone())
                .or_insert_with(|| FileDefinitions::read(&function.file, source(&function.file)?))
                .as_ref()
                .is_some_and(|file| file.stands_alone(&function.name))
    });
    functions
}

/// Whether `test` can hand the function `name` it imports no object of another
/// workspace file: `quote(Order(5))` runs whatever `Order` defines once
/// `quote` reads `order.total`. So the test's file imports nothing but `name`,
/// pytest, `unittest` and modules that run no workspace code, and the test
/// asks for no fixture that may build such an object. A test around which a
/// fixture, a hook or a `conftest.py` replaces names may run the owner in the
/// function's place, so it keeps the `mocked_module` limit instead.
pub(super) fn reads_no_workspace_object(test: &PythonTest, name: &str) -> bool {
    let replaced = &test.constant_rebinding;
    if replaced.fixture_substitution
        || !replaced.around_stores.indirect.is_empty()
        || !replaced.around_stores.plain.is_empty()
        || test_has_mocked_module(test)
    {
        return false;
    }
    let known = |module: &str| {
        let first = module.split('.').next().unwrap_or(module);
        SELF_CONTAINED_MODULES.contains(&first) || matches!(first, "pytest" | "unittest")
    };
    test.imports.iter().all(|import| {
        if import.source_module.is_empty() {
            known(&import.imported)
        } else {
            import.imported == name || known(&import.source_module)
        }
    }) && test.fixtures.iter().all(|fixture| {
        test.direct_parametrized.contains(fixture)
            || test.generated_inputs.contains(fixture)
            || matches!(
                fixture.as_str(),
                "capfd" | "caplog" | "capsys" | "recwarn" | "tmp_path" | "tmpdir"
            )
    })
}

/// What one module-level name stands for.
#[derive(Default)]
struct Definition {
    /// Something in it cannot be read here.
    unknown: bool,
    /// The other names it uses that its own scope does not bind.
    uses: BTreeSet<String>,
    /// Those of `uses` it may change: read whole (`setattr(os, ..)`), or the
    /// root of a store (`os.go = ..`).
    open: BTreeSet<String>,
    /// Bound by an import and nothing else.
    imported: bool,
}

/// A module-level statement that may change what another name does: one that
/// calls something or stores to an attribute or an item as the file is
/// loaded, or a definition with a decorator or such a store.
struct Effect {
    uses: BTreeSet<String>,
    open: BTreeSet<String>,
}

/// The names a file binds at module level.
pub(in crate::analysis::language::python) struct FileDefinitions {
    by_name: BTreeMap<String, Definition>,
}

impl FileDefinitions {
    /// None when the file does not parse or a star import of it may bind any
    /// name.
    pub(in crate::analysis::language::python) fn read(file: &Path, source: &str) -> Option<Self> {
        let module = parse_module_shared(file, source).ok()?;
        let Mod::Module(module) = module.as_ref() else {
            return None;
        };
        let mut by_name = BTreeMap::new();
        let mut effects = Vec::new();
        read_module_level(&module.body, &mut by_name, &mut effects)?;
        let mut read = Self { by_name };
        read.apply(effects);
        Some(read)
    }

    /// Makes unknown what a statement that reads something unknown can change.
    fn apply(&mut self, mut effects: Vec<Effect>) {
        loop {
            let (changing, rest): (Vec<_>, Vec<_>) = effects
                .into_iter()
                .partition(|effect| effect.uses.iter().any(|name| !self.stands_alone(name)));
            if changing.is_empty() {
                return;
            }
            for effect in changing {
                self.forget(&effect);
            }
            effects = rest;
        }
    }

    /// A module it only reads a member of stays as it is; a definition of the
    /// file, and what that one uses, does not.
    fn forget(&mut self, effect: &Effect) {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut open = vec![(effect.uses.clone(), effect.open.clone())];
        while let Some((uses, changed)) = open.pop() {
            for name in uses {
                let Some(definition) = self.by_name.get_mut(&name) else {
                    continue;
                };
                if (definition.imported && !changed.contains(&name)) || !seen.insert(name) {
                    continue;
                }
                definition.unknown = true;
                open.push((definition.uses.clone(), definition.open.clone()));
            }
        }
    }

    /// Whether the module-level `name` and everything it uses can be read
    /// here, so that calling it runs no code of another workspace file.
    pub(in crate::analysis::language::python) fn stands_alone(&self, name: &str) -> bool {
        let mut seen = BTreeSet::from([name]);
        let mut open = vec![name];
        while let Some(name) = open.pop() {
            match self.by_name.get(name) {
                Some(definition) if definition.unknown => return false,
                Some(definition) => open.extend(
                    definition
                        .uses
                        .iter()
                        .map(String::as_str)
                        .filter(|used| seen.insert(used)),
                ),
                None if computes(name) => {}
                None => return false,
            }
        }
        true
    }
}

/// Whether the builtin `name` only computes. `map` and `filter` call what they
/// are given.
fn computes(name: &str) -> bool {
    (INERT_BUILTINS.contains(&name) && !matches!(name, "map" | "filter"))
        || matches!(name, "__name__" | "__file__" | "__doc__")
        || matches!(
            name,
            "SystemExit" | "KeyboardInterrupt" | "StopIteration" | "Exception"
        )
        || name.ends_with("Error")
}

/// Adds the bindings of `statements` and of the blocks nested in them, function
/// and class bodies excluded. None at a star import, or when the file can
/// bind its names through `globals()`, `exec` or `eval`.
fn read_module_level(
    statements: &[Stmt],
    by_name: &mut BTreeMap<String, Definition>,
    effects: &mut Vec<Effect>,
) -> Option<()> {
    for statement in statements {
        let mut bound = BTreeSet::new();
        match statement {
            Stmt::Import(_) | Stmt::ImportFrom(_) => {
                for (name, known) in imported_names(statement)? {
                    let definition = by_name.entry(name).or_insert_with(|| Definition {
                        imported: true,
                        ..Definition::default()
                    });
                    definition.unknown |= !known;
                }
                continue;
            }
            Stmt::FunctionDef(function) => {
                bound.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                bound.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                bound.insert(class.name.to_string());
            }
            _ => {
                visit_statement_exprs(statement, &mut |expression| {
                    if let Expr::Name(name) = expression
                        && !matches!(name.ctx, ExprContext::Load)
                    {
                        bound.insert(name.id.to_string());
                    }
                });
                for block in super::super::admission::nested_blocks(statement) {
                    read_module_level(block, by_name, effects)?;
                }
            }
        }
        // `global impl` in one function changes what `impl` is for the others.
        visit_statements(std::slice::from_ref(statement), &mut |inner| {
            if let Stmt::Global(global) = inner {
                for name in &global.names {
                    by_name.entry(name.to_string()).or_default().unknown = true;
                }
            }
        });
        let read = Scope::read(statement);
        if ["globals", "exec", "eval"]
            .iter()
            .any(|name| read.uses.contains(*name))
        {
            return None;
        }
        if has_effect(statement) {
            effects.push(Effect {
                uses: read.uses.clone(),
                open: read.open.clone(),
            });
        }
        for name in bound {
            let definition = by_name.entry(name).or_default();
            definition.imported = false;
            definition.unknown |= read.unknown;
            definition.uses.extend(read.uses.iter().cloned());
            definition.open.extend(read.open.iter().cloned());
        }
    }
    Some(())
}

/// Whether loading the file may change an object through `statement`. A
/// decorator of pytest only marks what it decorates, and a store to `self` or
/// `cls` changes no other name.
fn has_effect(statement: &Stmt) -> bool {
    let decorators = match statement {
        Stmt::FunctionDef(function) => Some(&function.decorator_list),
        Stmt::AsyncFunctionDef(function) => Some(&function.decorator_list),
        Stmt::ClassDef(class) => Some(&class.decorator_list),
        _ => None,
    };
    let is_definition = decorators.is_some();
    let mut changes = decorators
        .into_iter()
        .flatten()
        .any(|decorator| store_root(decorator) != Some("pytest"));
    let changes_other = |target: &Expr| !matches!(store_root(target), Some("self" | "cls"));
    visit_statements(std::slice::from_ref(statement), &mut |inner| {
        visit_statement_exprs(inner, &mut |expression| {
            changes |= match expression {
                Expr::Attribute(attribute) => {
                    !matches!(attribute.ctx, ExprContext::Load) && changes_other(expression)
                }
                Expr::Subscript(subscript) => {
                    !matches!(subscript.ctx, ExprContext::Load) && changes_other(expression)
                }
                Expr::Call(_) => !is_definition,
                _ => false,
            };
        });
    });
    changes
}

/// The name an expression such as `K.go` or `pytest.mark.slow(..)` starts from.
fn store_root(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => store_root(&attribute.value),
        Expr::Subscript(subscript) => store_root(&subscript.value),
        Expr::Call(call) => store_root(&call.func),
        _ => None,
    }
}

/// The names an import statement binds, and whether each comes from a module
/// that runs no workspace code. None for a star import.
fn imported_names(statement: &Stmt) -> Option<Vec<(String, bool)>> {
    let known =
        |module: &str| SELF_CONTAINED_MODULES.contains(&module.split('.').next().unwrap_or(module));
    match statement {
        Stmt::Import(import) => Some(
            import
                .names
                .iter()
                .map(|alias| {
                    let module = alias.name.as_str();
                    let name = alias.asname.as_ref().map_or_else(
                        || module.split('.').next().unwrap_or(module),
                        |name| name.as_str(),
                    );
                    (name.to_string(), known(module))
                })
                .collect(),
        ),
        Stmt::ImportFrom(import) => {
            let level = import.level.as_ref().map_or(0, |level| level.to_u32());
            let known = level == 0
                && import
                    .module
                    .as_ref()
                    .is_some_and(|module| known(module.as_str()));
            import
                .names
                .iter()
                .map(|alias| {
                    let imported = alias.name.as_str();
                    let name = alias.asname.as_ref().unwrap_or(&alias.name);
                    (imported != "*")
                        .then(|| (name.to_string(), known && !starts_other_code(imported)))
                })
                .collect()
        }
        _ => Some(Vec::new()),
    }
}

/// Members of `os` and `sys` that run a program or give out loaded modules.
fn starts_other_code(member: &str) -> bool {
    matches!(member, "system" | "popen" | "startfile" | "modules")
        || ["exec", "spawn", "posix_spawn", "fork"]
            .iter()
            .any(|prefix| member.starts_with(prefix))
}

/// What one module-level statement, nested scopes included, binds and uses.
struct Scope;

impl Scope {
    fn read(statement: &Stmt) -> Definition {
        let one = std::slice::from_ref(statement);
        let mut result = Definition::default();
        // Names whose value the statement's caller or an iteration decides.
        let mut given: BTreeSet<String> = BTreeSet::new();
        // Functions and classes defined inside, whose bodies are read too.
        let mut defined: BTreeSet<String> = BTreeSet::new();
        // Names bound by an import inside.
        let mut imported: BTreeSet<String> = BTreeSet::new();
        // `name = value` and `with value as name`, and every store of a name.
        let mut values: Vec<(String, BTreeSet<String>)> = Vec::new();
        let mut stores: BTreeMap<String, usize> = BTreeMap::new();
        let mut loads: BTreeSet<String> = BTreeSet::new();
        // How often a name is read, and how often only for a member of it.
        let mut reads: BTreeMap<String, usize> = BTreeMap::new();
        let mut member_reads: BTreeMap<String, usize> = BTreeMap::new();
        let mut value_of = |target: &Expr, value: &Expr| {
            if let Expr::Name(name) = target {
                let mut names = BTreeSet::new();
                walk_expr(value, &mut |part| {
                    if let Expr::Name(part) = part {
                        names.insert(part.id.to_string());
                    }
                });
                values.push((name.id.to_string(), names));
            }
        };
        let mut outermost = true;
        visit_statements(one, &mut |inner| {
            let first = std::mem::take(&mut outermost);
            match inner {
                Stmt::FunctionDef(function) => {
                    given.extend(parameter_names(&function.args));
                    if !first {
                        defined.insert(function.name.to_string());
                    }
                }
                Stmt::AsyncFunctionDef(function) => {
                    given.extend(parameter_names(&function.args));
                    if !first {
                        defined.insert(function.name.to_string());
                    }
                }
                Stmt::ClassDef(class) if !first => {
                    defined.insert(class.name.to_string());
                }
                Stmt::Assign(assign) => {
                    if let [target] = assign.targets.as_slice() {
                        value_of(target, &assign.value);
                    }
                }
                Stmt::With(with) => {
                    for item in &with.items {
                        if let Some(target) = &item.optional_vars {
                            value_of(target, &item.context_expr);
                        }
                    }
                }
                Stmt::Try(block) => given.extend(handler_names(&block.handlers)),
                Stmt::TryStar(block) => given.extend(handler_names(&block.handlers)),
                Stmt::Import(_) | Stmt::ImportFrom(_) => match imported_names(inner) {
                    Some(names) => {
                        for (name, known) in names {
                            result.unknown |= !known;
                            imported.insert(name);
                        }
                    }
                    None => result.unknown = true,
                },
                _ => {}
            }
            visit_statement_exprs(inner, &mut |expression| match expression {
                Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                    *reads.entry(name.id.to_string()).or_default() += 1;
                    loads.insert(name.id.to_string());
                }
                Expr::Attribute(attribute) if matches!(attribute.ctx, ExprContext::Load) => {
                    if let Expr::Name(name) = attribute.value.as_ref() {
                        *member_reads.entry(name.id.to_string()).or_default() += 1;
                    }
                }
                Expr::Name(name) => *stores.entry(name.id.to_string()).or_default() += 1,
                Expr::Lambda(lambda) => given.extend(parameter_names(&lambda.args)),
                _ => {}
            });
        });
        // A local made only from names that are read here is no value the
        // caller supplies: `parser = argparse.ArgumentParser()`.
        let mut made: BTreeSet<String> = BTreeSet::new();
        loop {
            let before = made.len();
            for (name, count) in &stores {
                let own: Vec<_> = values.iter().filter(|(bound, _)| bound == name).collect();
                if own.len() == *count
                    && !given.contains(name)
                    && own.iter().flat_map(|(_, names)| names).all(|used| {
                        made.contains(used) || !(given.contains(used) || stores.contains_key(used))
                    })
                {
                    made.insert(name.clone());
                }
            }
            if made.len() == before {
                break;
            }
        }
        let supplied = |name: &str| {
            given.contains(name) || (stores.contains_key(name) && !made.contains(name))
        };
        visit_statements(one, &mut |inner| {
            visit_statement_exprs(inner, &mut |expression| match expression {
                Expr::Attribute(attribute) => {
                    result.unknown |= starts_other_code(attribute.attr.as_str());
                }
                Expr::Call(call) => {
                    result.unknown |= !callee_is_read(&call.func, &supplied, &stores);
                    // `sorted(rows, key=rank)` calls `rank`.
                    result.unknown |= call.keywords.iter().any(|keyword| {
                        keyword.arg.as_ref().is_some_and(|name| name.as_str() == "key")
                            && matches!(&keyword.value, Expr::Name(name) if supplied(name.id.as_str()))
                    });
                }
                _ => {}
            });
        });
        result.uses = loads
            .into_iter()
            .filter(|name| {
                !given.contains(name)
                    && !stores.contains_key(name)
                    && !defined.contains(name)
                    && !imported.contains(name)
            })
            .collect();
        result.open = result
            .uses
            .iter()
            .filter(|name| reads.get(*name) != member_reads.get(*name))
            .cloned()
            .collect();
        result
    }
}

/// Whether what a call runs is a name the scan follows, or a method that runs
/// no code the caller supplies.
fn callee_is_read(
    callee: &Expr,
    supplied: &impl Fn(&str) -> bool,
    stores: &BTreeMap<String, usize>,
) -> bool {
    match callee {
        // A local's value is not followed to a function.
        Expr::Name(name) => !supplied(name.id.as_str()) && !stores.contains_key(name.id.as_str()),
        Expr::Attribute(attribute) => {
            if VALUE_METHODS.contains(&attribute.attr.as_str()) {
                return true;
            }
            let mut root = attribute.value.as_ref();
            loop {
                root = match root {
                    Expr::Attribute(attribute) => &attribute.value,
                    Expr::Call(call) => &call.func,
                    Expr::Name(name) => return !supplied(name.id.as_str()),
                    Expr::Constant(_) | Expr::JoinedStr(_) => return true,
                    _ => return false,
                };
            }
        }
        _ => false,
    }
}

fn parameter_names(arguments: &ast::Arguments) -> Vec<String> {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .map(|argument| argument.def.arg.to_string())
        .chain(
            [&arguments.vararg, &arguments.kwarg]
                .into_iter()
                .flatten()
                .map(|argument| argument.arg.to_string()),
        )
        .collect()
}

fn handler_names(handlers: &[ast::ExceptHandler]) -> impl Iterator<Item = String> + '_ {
    handlers
        .iter()
        .filter_map(|ast::ExceptHandler::ExceptHandler(handler)| {
            handler.name.as_ref().map(ToString::to_string)
        })
}
