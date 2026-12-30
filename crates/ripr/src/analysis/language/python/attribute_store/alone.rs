//! Whether a file only stores the attributes of a library module (#20401).
//!
//! `sqlite3.connect = None` in a conftest cannot reach a function that never
//! uses `sqlite3`, but it can still keep the test from running: a fixture may
//! skip when a connection fails, a hook may add a skip mark, a helper may hide
//! the error. Such code can sit in any module the test's files import. So this
//! accepts a file only when the stored module is named nowhere but in its
//! import, the stores and a read that saves the original before the store, and
//! when every import is of a library module known not to use the stored ones.

use super::super::PythonImport;
use super::super::module_constants::visit_statements;
use super::super::owners_tests::{collect_imports_from_statements, decorator_names};
use super::super::unrelated_patch::{every_expr, every_expr_but_types};
use rustpython_parser::ast::{Expr, ExprContext, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Whether anything of a file can read an attribute it stores.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) enum Alone {
    /// No file.
    #[default]
    Absent,
    /// Something may, or this cannot tell.
    No,
    /// Nothing does, unless one of these imports can: what the file imports
    /// beside the known library modules.
    Yes(Vec<String>),
}

/// Modules whose attributes a file may store: neither the interpreter, pytest
/// nor a [`QUIET_MODULES`] entry uses them.
const STORED_MODULES: &[&str] = &["ftplib", "smtplib", "socket", "sqlite3", "webbrowser"];

/// Modules that use none of [`STORED_MODULES`] and hand out no way to reach
/// another module.
const QUIET_MODULES: &[&str] = &[
    "__future__",
    "abc",
    "base64",
    "collections",
    "collections.abc",
    "contextlib",
    "copy",
    "csv",
    "dataclasses",
    "datetime",
    "decimal",
    "enum",
    "fractions",
    "functools",
    "hashlib",
    "io",
    "itertools",
    "json",
    "logging",
    "math",
    "operator",
    "os",
    "os.path",
    "pathlib",
    "re",
    "string",
    "textwrap",
    "time",
    "typing",
];

/// `pytest_*` hooks that choose, mark, run and report no test.
const SESSION_HOOKS: &[&str] = &[
    "pytest_addoption",
    "pytest_configure",
    "pytest_report_header",
    "pytest_sessionfinish",
    "pytest_sessionstart",
    "pytest_unconfigure",
];

/// Names that reach an object no import shows.
const OPAQUE_NAMES: &[&str] = &[
    "__builtins__",
    "__import__",
    "eval",
    "exec",
    "getfixturevalue",
    "globals",
    "locals",
    "modules",
    "pytest_plugins",
    "usefixtures",
    "vars",
];

/// Names a conftest uses to skip a test, load a plugin or reach the test's
/// module.
const CONFTEST_NAMES: &[&str] = &[
    "exit",
    "fail",
    "getattr",
    "importorskip",
    "outcomes",
    "pluginmanager",
    "request",
    "skip",
    "skipif",
    "xfail",
];

/// The imports of `statements`, at any depth, that are not of a quiet library
/// module: `pkg.calc.price` for `from pkg.calc import price`. `None` when an
/// import cannot be named, or is of a module in [`STORED_MODULES`].
pub(in super::super) fn loud_imports(statements: &[Stmt]) -> Option<Vec<String>> {
    let imports = Imports::read(statements)?;
    imports.stored.is_empty().then_some(imports.other)
}

struct Imports {
    /// The names bound to a module of [`STORED_MODULES`].
    stored: BTreeMap<String, String>,
    other: Vec<String>,
}

impl Imports {
    fn read(statements: &[Stmt]) -> Option<Self> {
        let mut imports: Vec<PythonImport> = Vec::new();
        let mut relative = false;
        visit_statements(statements, &mut |stmt| {
            if let Stmt::ImportFrom(from) = stmt {
                relative |= from
                    .level
                    .as_ref()
                    .is_some_and(|level| level.to_usize() > 0);
            }
            if matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)) {
                imports.extend(collect_imports_from_statements(
                    Path::new("conftest.py"),
                    std::slice::from_ref(stmt),
                ));
            }
        });
        if relative {
            return None;
        }
        let mut read = Self {
            stored: BTreeMap::new(),
            other: Vec::new(),
        };
        let mut bound: BTreeMap<&str, &PythonImport> = BTreeMap::new();
        for import in &imports {
            if import.imported == "*"
                || bound
                    .insert(import.alias.as_str(), import)
                    .is_some_and(|other| other != import)
            {
                return None;
            }
            let module = match import.source_module.as_str() {
                "" => import.imported.as_str(),
                module => module,
            };
            if module == "pytest" || QUIET_MODULES.contains(&module) {
                continue;
            }
            if !STORED_MODULES.contains(&module.split('.').next().unwrap_or_default()) {
                read.other.push(match import.source_module.as_str() {
                    "" => import.imported.clone(),
                    module => format!("{module}.{}", import.imported),
                });
            } else if import.source_module.is_empty() && STORED_MODULES.contains(&module) {
                read.stored.insert(import.alias.clone(), module.to_string());
            } else {
                return None;
            }
        }
        Some(read)
    }
}

/// `(alias, attr)` for `alias.attr`, when `alias` is a module in `stored`.
fn stored_attribute(expr: &Expr, stored: &BTreeMap<String, String>) -> Option<(String, String)> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    let Expr::Name(root) = attribute.value.as_ref() else {
        return None;
    };
    stored
        .contains_key(root.id.as_str())
        .then(|| (root.id.to_string(), attribute.attr.to_string()))
}

/// Read whether `statements`, a whole file, only store library attributes.
pub(in super::super) fn read_alone(statements: &[Stmt], is_conftest: bool) -> Alone {
    let Some(imports) = Imports::read(statements) else {
        return Alone::No;
    };
    if runs_other_code(statements, is_conftest)
        || !names_only_for_stores(statements, is_conftest, &imports.stored)
    {
        return Alone::No;
    }
    Alone::Yes(imports.other)
}

/// Where a store or a saved read is: the top-level statement and the offset.
type Place = (usize, usize);

/// Whether each use of a name in `stored` is a store to `name.attr`, or a
/// conftest's `real = name.attr` before the only top-level statement that
/// stores it, and whether the file stores no attribute of anything else.
fn names_only_for_stores(
    statements: &[Stmt],
    is_conftest: bool,
    stored: &BTreeMap<String, String>,
) -> bool {
    let mut only_stores = true;
    let mut names = 0_usize;
    let mut stores: BTreeMap<(String, String), BTreeSet<Place>> = BTreeMap::new();
    let mut saved: Vec<((String, String), Place)> = Vec::new();
    for (index, item) in statements.iter().enumerate() {
        let item = std::slice::from_ref(item);
        every_expr_but_types(item, &mut |expr| match expr {
            Expr::Name(name) => names += usize::from(stored.contains_key(name.id.as_str())),
            Expr::Attribute(attribute) if attribute.ctx != ExprContext::Load => {
                let place = (index, usize::from(attribute.range().start()));
                match stored_attribute(expr, stored) {
                    Some(key) if attribute.ctx == ExprContext::Store => {
                        only_stores &= !key.1.starts_with("__");
                        stores.entry(key).or_default().insert(place);
                    }
                    Some(_) => only_stores = false,
                    // The test's own object, or pytest's settings.
                    None => {
                        only_stores &= matches!(attribute.value.as_ref(), Expr::Name(root)
                            if matches!(root.id.as_str(), "self" | "config"));
                    }
                }
            }
            _ => {}
        });
        visit_statements(item, &mut |stmt| {
            if let Stmt::Assign(assign) = stmt
                && assign
                    .targets
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_)))
                && let Some(key) = stored_attribute(&assign.value, stored)
            {
                saved.push((key, (index, usize::from(assign.value.range().start()))));
            }
        });
    }
    let saves_the_original = |(key, (index, at)): &((String, String), Place)| {
        is_conftest
            && stores.get(key).is_some_and(|places| {
                places
                    .iter()
                    .all(|(item, store)| item == index && at < store)
            })
    };
    only_stores
        && saved.iter().all(saves_the_original)
        && names == saved.len() + stores.values().map(BTreeSet::len).sum::<usize>()
}

/// Whether the file runs, selects or reaches something its text does not show.
fn runs_other_code(statements: &[Stmt], is_conftest: bool) -> bool {
    let refused = |name: &str| {
        OPAQUE_NAMES.contains(&name)
            || (is_conftest && CONFTEST_NAMES.contains(&name))
            || (name.starts_with("pytest_") && !SESSION_HOOKS.contains(&name))
    };
    let mut other = false;
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => {
            // A fixture's parameter may be a plugin's fixture, which can use
            // the stored module.
            let is_fixture = decorator_names(&function.decorator_list)
                .iter()
                .any(|name| name.contains("fixture"));
            let args = &function.args;
            let parameters = || {
                args.posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
            };
            other |= refused(function.name.as_str())
                || parameters().any(|arg| refused(arg.def.arg.as_str()))
                || (is_fixture
                    && parameters().any(|arg| {
                        arg.default.is_none() && !matches!(arg.def.arg.as_str(), "self" | "cls")
                    }));
        }
        Stmt::ImportFrom(import) => {
            other |= import
                .names
                .iter()
                .any(|alias| refused(alias.name.as_str()));
        }
        Stmt::AsyncFunctionDef(_)
        | Stmt::AsyncFor(_)
        | Stmt::AsyncWith(_)
        | Stmt::Match(_)
        | Stmt::TryStar(_) => other = true,
        _ => {}
    });
    every_expr(statements, &mut |expr| match expr {
        Expr::Name(name) => other |= refused(name.id.as_str()),
        Expr::Attribute(attribute) => other |= refused(attribute.attr.as_str()),
        _ => {}
    });
    other
}
