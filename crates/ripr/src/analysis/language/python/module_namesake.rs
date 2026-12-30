//! A module-level name that a nested function only shares (#21882).
//!
//! `Server.run` defines `def app(environ)`, and the module binds `app` to a
//! function or object of its own. A test that calls `lib.app()` runs the
//! second one, so it is no test of the nested function. The module's own
//! `app` may still run the nested one (`app = make(handler)`, or a function
//! that calls the factory), so this module follows every module-level name
//! that can lead to the enclosing definition. What it cannot follow counts as
//! leading there.

use super::module_constants::{mentions_identifier, visit_exprs_in_statements, visit_statements};
use super::related_tests::{
    import_source_module_matches_owner, submodule_receivers, test_binds_local,
};
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Names that look other names up at run time.
const REFLECTIVE: [&str; 8] = [
    "eval",
    "exec",
    "getattr",
    "globals",
    "import_module",
    "locals",
    "vars",
    "__import__",
];

/// What one top-level statement binds and mentions.
struct Unit {
    binds: BTreeSet<String>,
    uses: BTreeSet<String>,
    kind: Kind,
    /// Whether what it binds can keep a function for later: a value or a
    /// class, not a `def`.
    keeps: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A `def` or `class`: its body runs only when it is used.
    Definition,
    /// `name = value`.
    Assignment,
    Import,
    /// Anything else runs once, and may store what it builds in any name.
    Other,
}

/// Record, for each nested function whose name the module binds to something
/// that cannot run it, the module-level names that can.
pub(super) fn mark_module_namesakes(file: &Path, module: &[Stmt], owners: &mut [PythonOwner]) {
    let nested: Vec<usize> = owners
        .iter()
        .enumerate()
        .filter(|(_, owner)| is_nested(owner))
        .map(|(at, _)| at)
        .collect();
    if nested.is_empty() {
        return;
    }
    let units: Vec<Unit> = module.iter().map(|stmt| unit(file, stmt)).collect();
    for at in nested {
        let owner = &mut owners[at];
        let root = owner.qualified_name.split('.').next().unwrap_or_default();
        let mut binders = units
            .iter()
            .filter(|unit| unit.binds.contains(owner.name.as_str()));
        let plain = binders
            .next()
            .is_some_and(|unit| matches!(unit.kind, Kind::Definition | Kind::Assignment));
        if !plain || binders.next().is_some() {
            continue;
        }
        let reaching = names_reaching(root, &owner.name, &units);
        if !reaching.contains(owner.name.as_str()) {
            owner.term_facts.module_namesake_reach =
                Some(reaching.into_iter().map(str::to_string).collect());
        }
    }
}

fn is_nested(owner: &PythonOwner) -> bool {
    owner.owner_kind == Some(crate::domain::OwnerKind::Function)
        && owner.qualified_name.contains('.')
}

fn unit(file: &Path, stmt: &Stmt) -> Unit {
    let mut uses = BTreeSet::new();
    visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| {
        if let Expr::Name(name) = expr {
            uses.insert(name.id.to_string());
        }
    });
    let mut binds = BTreeSet::new();
    let kind = match stmt {
        Stmt::FunctionDef(function) => {
            binds.insert(function.name.to_string());
            Kind::Definition
        }
        Stmt::AsyncFunctionDef(function) => {
            binds.insert(function.name.to_string());
            Kind::Definition
        }
        Stmt::ClassDef(class) => {
            binds.insert(class.name.to_string());
            Kind::Definition
        }
        Stmt::Assign(assign)
            if assign
                .targets
                .iter()
                .all(|target| matches!(target, Expr::Name(_))) =>
        {
            bound_by(stmt, &mut binds);
            Kind::Assignment
        }
        Stmt::Import(_) => {
            bound_by(stmt, &mut binds);
            Kind::Import
        }
        Stmt::ImportFrom(import) => {
            bound_by(stmt, &mut binds);
            if may_import_back(file, import) {
                uses.insert(REFLECTIVE[0].to_string());
            }
            Kind::Import
        }
        _ => {
            visit_statements(std::slice::from_ref(stmt), &mut |inner| {
                bound_by(inner, &mut binds);
            });
            Kind::Other
        }
    };
    // `global app` in a function rebinds the module's name.
    visit_statements(std::slice::from_ref(stmt), &mut |inner| {
        if let Stmt::Global(global) = inner {
            binds.extend(global.names.iter().map(|name| name.to_string()));
        }
    });
    let keeps =
        kind != Kind::Import && !matches!(stmt, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_));
    Unit {
        binds,
        uses,
        kind,
        keeps,
    }
}

/// The names one statement binds itself.
fn bound_by(stmt: &Stmt, binds: &mut BTreeSet<String>) {
    let mut target = |target: &Expr| target_names(target, binds);
    match stmt {
        Stmt::FunctionDef(function) => {
            binds.insert(function.name.to_string());
        }
        Stmt::AsyncFunctionDef(function) => {
            binds.insert(function.name.to_string());
        }
        Stmt::ClassDef(class) => {
            binds.insert(class.name.to_string());
        }
        Stmt::Assign(assign) => assign.targets.iter().for_each(target),
        Stmt::AnnAssign(assign) => target(&assign.target),
        Stmt::AugAssign(assign) => target(&assign.target),
        Stmt::For(stmt) => target(&stmt.target),
        Stmt::AsyncFor(stmt) => target(&stmt.target),
        Stmt::With(stmt) => stmt
            .items
            .iter()
            .filter_map(|item| item.optional_vars.as_deref())
            .for_each(target),
        Stmt::Import(import) => binds.extend(import.names.iter().map(alias_name)),
        Stmt::ImportFrom(import) => binds.extend(import.names.iter().map(alias_name)),
        _ => {}
    }
}

fn target_names(target: &Expr, binds: &mut BTreeSet<String>) {
    match target {
        Expr::Name(name) => {
            binds.insert(name.id.to_string());
        }
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|part| target_names(part, binds)),
        Expr::List(list) => list.elts.iter().for_each(|part| target_names(part, binds)),
        Expr::Starred(starred) => target_names(&starred.value, binds),
        _ => {}
    }
}

fn alias_name(alias: &ast::Alias) -> String {
    let name = alias.asname.as_ref().map_or_else(
        || alias.name.as_str().split('.').next().unwrap_or_default(),
        |name| name.as_str(),
    );
    name.to_string()
}

/// Whether the import may take a name from a module that itself uses this
/// file: a relative import, a star import, or one from a package on the
/// file's own path.
fn may_import_back(file: &Path, import: &ast::StmtImportFrom) -> bool {
    let relative = import.level.is_some_and(|level| level.to_u32() > 0);
    let star = import.names.iter().any(|alias| alias.name.as_str() == "*");
    let package = import
        .module
        .as_ref()
        .and_then(|module| module.as_str().split('.').next())
        .unwrap_or_default();
    relative || star || file.components().any(|part| part.as_os_str() == package)
}

/// The module-level names whose use may run a function nested in `root`.
fn names_reaching<'m>(root: &'m str, namesake: &str, units: &'m [Unit]) -> BTreeSet<&'m str> {
    let defined: BTreeSet<&str> = units
        .iter()
        .filter(|unit| unit.kind != Kind::Import)
        .flat_map(|unit| unit.binds.iter().map(String::as_str))
        .collect();
    let mut reaching = names_fed_by(root, namesake, units);
    reaching.insert(root);
    loop {
        let before = reaching.len();
        // The enclosing definition's own mentions are of its locals.
        for unit in units.iter().filter(|unit| !unit.binds.contains(root)) {
            let leads = unit.uses.iter().any(|name| {
                reaching.contains(name.as_str()) || REFLECTIVE.contains(&name.as_str())
            });
            if !leads {
                continue;
            }
            reaching.extend(unit.binds.iter().map(String::as_str));
            // `app.append(make())`, and `app` filled by a function.
            reaching.extend(defined.iter().filter(|name| {
                (unit.kind == Kind::Other || **name == namesake) && unit.uses.contains(**name)
            }));
        }
        if reaching.len() == before {
            return reaching;
        }
    }
}

/// The module-level names in which the enclosing definition may leave the
/// nested function, or itself: a name it declares `global`, a cache it fills,
/// the list its decorator appends to, the base class that keeps its
/// subclasses. The shared name is its own local.
fn names_fed_by<'m>(root: &str, namesake: &str, units: &'m [Unit]) -> BTreeSet<&'m str> {
    let mut fed = BTreeSet::new();
    let mut seen = BTreeSet::from([namesake]);
    let mut open = vec![root];
    while let Some(name) = open.pop() {
        if !seen.insert(name) {
            continue;
        }
        for unit in units.iter().filter(|unit| unit.binds.contains(name)) {
            if name == root {
                fed.extend(unit.binds.iter().map(String::as_str));
            }
            if unit.keeps {
                fed.extend(unit.binds.get(name).map(String::as_str));
            }
            open.extend(unit.uses.iter().map(String::as_str));
        }
    }
    fed
}

/// Whether the test takes the owner's name from the module, where it is
/// something else, and mentions nothing that may run the nested function.
pub(super) fn test_uses_namesake(test: &PythonTest, owner: &PythonOwner) -> bool {
    let Some(reaching) = &owner.term_facts.module_namesake_reach else {
        return false;
    };
    let from_module = test.imports.iter().any(|import| {
        (import.imported == owner.name || import.imported == "*")
            && import_source_module_matches_owner(import, owner, &test.file)
            || !submodule_receivers(import, owner, &test.file).is_empty()
    });
    from_module
        && !test_binds_local(test, &owner.name)
        && !test.constant_rebinding.assigns_attribute(&owner.name)
        && !test_texts(test).any(|text| {
            REFLECTIVE
                .iter()
                .any(|name| mentions_identifier(text, name))
        })
        && !reaching.iter().any(|name| {
            test_texts(test).any(|text| mentions_identifier(text, name))
                || test.imports.iter().any(|import| import.imported == *name)
        })
}

/// The test's own body, the helpers it calls and the fixtures it requests.
fn test_texts(test: &PythonTest) -> impl Iterator<Item = &str> {
    std::iter::once(test.body_text.as_str())
        .chain(test.replacing_helpers.iter().map(String::as_str))
        .chain(
            test.value_helpers
                .iter()
                .map(|helper| helper.body_text.as_str()),
        )
        .chain(
            test.fixture_defs
                .iter()
                .map(|fixture| fixture.body_text.as_str()),
        )
}
