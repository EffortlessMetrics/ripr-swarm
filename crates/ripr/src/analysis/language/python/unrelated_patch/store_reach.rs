//! Whether an attribute store around a test can meet the owner (#20401, #21099).
//!
//! Two questions, asked in opposite directions. A store the line read of
//! `fixture_substitution.rs` sees withholds the credit unless
//! [`StoreReach::clears`] shows it is out of reach. A store only the syntax
//! read sees withholds it when [`StoreReach::may_meet`] finds a way from the
//! owner to the stored attribute; most such stores have nothing to do with
//! the owner.
//!
//! The owner's file is read once; each store and test asks only name sets.

use super::super::attribute_store::{AttributeStore, loud_imports, with_own_imports};
use super::super::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements,
};
use super::super::module_value::names_stdlib_module;
use super::super::related_tests::owner_module_paths;
use super::super::source_utils::text_for_range;
use super::own_file::{OwnFile, REBINDING_BUILTINS, called_with_literals};
use super::{PythonOwner, PythonTest, parse_module_result};
use crate::analysis::language::python::PythonImport;
use rustpython_parser::ast::{Expr, ExprContext, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(in super::super) struct StoreReach<'a> {
    owner: &'a PythonOwner,
    modules: Vec<String>,
    /// Set when the owner runs only code of its own file and that file
    /// imports nothing that could use a stored library module, before and
    /// after the edit: a store can hide what the old version called.
    own_file: Option<OwnFile>,
    /// The names that the owner and the definitions of its file it names
    /// mention, before or after the edit. `None` when it can reach any name.
    names: Option<BTreeSet<String>>,
    /// The imports of both versions of the file, at any depth, that `names`
    /// can use.
    imports: Vec<PythonImport>,
}

impl<'a> StoreReach<'a> {
    pub(in super::super) fn of(
        owner: &'a PythonOwner,
        source: &str,
        old_source: Option<&str>,
    ) -> Self {
        let mut reach = Self {
            owner,
            modules: owner_module_paths(&owner.file),
            own_file: None,
            names: None,
            imports: owner.imports.to_vec(),
        };
        if source.is_empty() {
            return reach;
        }
        let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
            return reach;
        };
        let quiet = |body: &[Stmt]| loud_imports(body).is_some_and(|loud| loud.is_empty());
        reach.imports = with_own_imports(&[], &module.body).into_owned();
        // What only the old version used can still be replaced: the edit then
        // hides behind the store.
        if let Some(old_source) = old_source
            && let Ok(Mod::Module(old)) = parse_module_result(&owner.file, old_source)
        {
            if quiet(&module.body) && quiet(&old.body) {
                reach.own_file = OwnFile::read(owner, &module.body, &old.body);
            }
            // An owner that the edit adds or renames ran nothing before it.
            reach.names = reached_names(owner, source, &module.body)
                .filter(|names| !names.is_empty())
                .zip(reached_names(owner, old_source, &old.body))
                .map(|(names, old)| &names | &old);
            reach
                .imports
                .extend(with_own_imports(&[], &old.body).into_owned());
        }
        reach.imports.retain(|import| {
            import.alias == "*"
                || reach.names.as_ref().is_none_or(|names| {
                    names.contains(import.alias.split('.').next().unwrap_or_default())
                })
        });
        reach
    }

    /// Whether nothing the owner, the test or what runs it uses is stored
    /// around `test`. The owner must run only code of its own file on
    /// literals ([`super::own_file`]), and neither the test's file, a conftest
    /// above it nor the owner's file may use the stored library module
    /// (`attribute_store::read_alone`).
    pub(in super::super) fn clears(&self, test: &PythonTest) -> bool {
        let (Some(own_file), Some(imports)) =
            (&self.own_file, &test.constant_rebinding.around_stores.alone)
        else {
            return false;
        };
        let from_owner = |import: &String| {
            self.modules.iter().any(|module| {
                import == module
                    || import
                        .strip_prefix(module.as_str())
                        .and_then(|rest| rest.strip_prefix('.'))
                        .is_some_and(|name| !name.contains('.'))
            })
        };
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("t.py"), &test.body_text)
        else {
            return false;
        };
        imports.iter().all(from_owner)
            && own_file.stays_for(test)
            && called_with_literals(self.owner, test, &module.body)
    }

    /// Whether `store` may replace something the owner uses, or the test
    /// itself. A store in a helper counts only where it replaces the owner or
    /// a name of the test: projects fake what the owner depends on that way
    /// (`monkeypatch.setattr(sys, "platform", "ios")`), and the changed line
    /// still runs (#22845).
    pub(in super::super) fn may_meet(&self, store: &AttributeStore, test: &PythonTest) -> bool {
        let parts: Vec<&str> = store.origin.split('.').collect();
        let named = |name: &str| self.names.as_ref().is_none_or(|names| names.contains(name));
        // What the interpreter and pytest call to run any test.
        if matches!(
            store.origin.as_str(),
            "sys.meta_path" | "sys.path_hooks" | "builtins.__import__"
        ) || parts.last() == Some(&"runtest")
            || matches!(parts[..], ["builtins", name] if !store.in_helper && named(name))
        {
            return true;
        }
        let reexports = self
            .owner
            .reexport_modules
            .iter()
            .chain(&self.owner.class_reexport_modules);
        // The module itself, or a package above it.
        if self.modules.iter().chain(reexports.clone()).any(|module| {
            same_module(&store.origin, module) || module.starts_with(&format!("{}.", store.origin))
        }) {
            return true;
        }
        let test_modules = owner_module_paths(&test.file);
        (1..parts.len()).any(|split| {
            let module = parts[..split].join(".");
            let path = &parts[split..];
            let first = path[0];
            let is = |other: &String| same_module(&module, other);
            // `names` holds the owner's own name and that of its class.
            let used = || {
                if store.in_helper {
                    return self.is_owner(path)
                        || path.len() == 1 && mentions_identifier(&test.body_text, first);
                }
                named(first)
                    && path
                        .get(1)
                        .is_none_or(|member| member.starts_with("__") || named(member))
            };
            (self.modules.iter().any(is) && used())
                || (reexports.clone().any(is)
                    && self.owner.qualified_name.split('.').next() == Some(first))
                || (test_modules.iter().any(is) && mentions_identifier(&test.body_text, first))
                || !store.in_helper
                    && self
                        .imports
                        .iter()
                        .any(|import| import_meets(import, &module, path, &named))
        })
    }

    /// Whether `path`, from the owner's module on, is the owner, its class,
    /// part of either, or what makes an object of that class.
    fn is_owner(&self, path: &[&str]) -> bool {
        let own: Vec<&str> = self.owner.qualified_name.split('.').collect();
        path.iter().zip(&own).all(|(left, right)| left == right)
            || path.first() == own.first()
                && path.get(1).is_some_and(|member| member.starts_with("__"))
    }
}

/// Whether two dotted paths may name one module: one is the other, or its end
/// (`shop.price` and `src.shop.price`).
fn same_module(left: &str, right: &str) -> bool {
    let ends = |long: &str, short: &str| {
        long.strip_suffix(short)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    !left.is_empty() && !right.is_empty() && (ends(left, right) || ends(right, left))
}

/// Whether code that uses `import` may read `module.path`. A library module's
/// attribute matters when the owner's file names it; any function of another
/// module may read that module's attributes.
fn import_meets(
    import: &PythonImport,
    module: &str,
    path: &[&str],
    named: &impl Fn(&str) -> bool,
) -> bool {
    let source = match import.source_module.as_str() {
        "" => import.imported.as_str(),
        module => module,
    };
    if !same_module(module, source) {
        return false;
    }
    let library = names_stdlib_module(source);
    // `from os import path` and a store on `os.path.exists`.
    let path = match path {
        [name, rest @ ..] if !import.source_module.is_empty() && *name == import.imported => rest,
        _ => path,
    };
    match path {
        [] => true,
        [name, ..] if library => named(name),
        [_] => true,
        // A class of the module, or a submodule the file names.
        [name, ..] => name.starts_with(char::is_uppercase) || named(name),
    }
}

/// The names in the text of the owner and, through them, of the top-level
/// definitions and assignments of its file. Empty when the owner is not found
/// there, `None` when it looks names up at run time or the file may bind it
/// in a way this does not read.
fn reached_names(owner: &PythonOwner, source: &str, body: &[Stmt]) -> Option<BTreeSet<String>> {
    crate::analysis::work_counts::record_python_text_read(source.len());
    let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for stmt in body {
        let (names, start) = match stmt {
            Stmt::Import(_) | Stmt::ImportFrom(_) => continue,
            Stmt::FunctionDef(node) => (vec![node.name.to_string()], first(&node.decorator_list)),
            Stmt::AsyncFunctionDef(node) => {
                (vec![node.name.to_string()], first(&node.decorator_list))
            }
            Stmt::ClassDef(node) => (vec![node.name.to_string()], first(&node.decorator_list)),
            other => (bound_names(other), None),
        };
        let start = start
            .unwrap_or(stmt.range())
            .start()
            .min(stmt.range().start());
        let text = text_for_range(source, TextRange::new(start, stmt.range().end()));
        for name in names {
            bound.entry(name).or_default().push(text.clone());
        }
    }
    let mut pending = vec![owner.qualified_name.split('.').next()?.to_string()];
    if !bound.contains_key(&pending[0]) {
        // The file may still have had one: imported, or set at run time.
        let had_one = with_own_imports(&[], body)
            .iter()
            .any(|import| import.alias == "*" || import.alias == pending[0])
            || REBINDING_BUILTINS
                .iter()
                .chain(&["__getattr__", "__dict__", "modules"])
                .any(|name| mentions_identifier(source, name));
        return (!had_one).then(BTreeSet::new);
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    while let Some(name) = pending.pop() {
        for text in bound.remove(&name).unwrap_or_default() {
            for word in text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
                if !word.is_empty() && names.insert(word.to_string()) {
                    pending.push(word.to_string());
                }
            }
        }
        names.insert(name);
    }
    names.insert(owner.name.clone());
    (!REBINDING_BUILTINS.iter().any(|name| names.contains(*name))).then_some(names)
}

fn first(decorators: &[Expr]) -> Option<TextRange> {
    decorators.first().map(Ranged::range)
}

/// The names a top-level statement that is no definition binds.
fn bound_names(stmt: &Stmt) -> Vec<String> {
    let stmt = std::slice::from_ref(stmt);
    let mut names = Vec::new();
    visit_exprs_in_statements(stmt, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Store
        {
            names.push(name.id.to_string());
        }
    });
    visit_statements(stmt, &mut |stmt| match stmt {
        Stmt::FunctionDef(node) => names.push(node.name.to_string()),
        Stmt::AsyncFunctionDef(node) => names.push(node.name.to_string()),
        Stmt::ClassDef(node) => names.push(node.name.to_string()),
        _ => {}
    });
    names
}
