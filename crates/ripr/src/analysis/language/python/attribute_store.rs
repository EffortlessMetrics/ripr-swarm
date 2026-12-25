//! Attribute stores in code that runs around a test (#20401).
//!
//! A `conftest.py` that does `sqlite3.connect = logging_connect` replaces
//! `sqlite3.connect` for every test below it, but it does not replace a
//! function that never calls it. This read records which attributes such code
//! stores, when it substitutes in no other way, so the `mocked_module` limit
//! can ask whether the owner can reach one of them
//! (`unrelated_patch::attribute_stores_miss_owner`).
//!
//! A store can also change what runs the test: `sys.meta_path`,
//! `builtins.__import__` or `pytest.Function.runtest` hides a failure without
//! touching the owner. So [`mark_harmless_stores`] accepts only an attribute of
//! a workspace module, of a class it defines, or of a listed library module.
//!
//! Every assigned `Imported.attr` is read, alone, in a tuple, in a chain or
//! annotated, as the target of a `for` or a `with`, also when the code imports the name itself (#21099). Every store is
//! blanked from the text and the caller's own substitution test runs on the
//! rest, so a form this read does not know keeps the limit.

use super::expr_full_name;
use super::module_constants::visit_statements;
use super::owners_tests::collect_imports_from_statements;
use super::related_tests::owner_module_paths;
use super::{PythonImport, PythonOwner, PythonTest};
use rustpython_parser::ast::{Expr, Ranged, Stmt, WithItem};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;

/// One `target = value` that replaces an attribute of an imported name.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AttributeStore {
    /// As the file writes it: `sqlite3.connect`.
    pub(super) target: String,
    /// The target with its import spelled out: `sqlite_utils.db.Database.close`
    /// for `Database.close` after `from sqlite_utils.db import Database`.
    pub(super) origin: String,
    pub(super) line: usize,
    /// Whether it leaves what runs the test alone ([`mark_harmless_stores`]).
    #[serde(default)]
    pub(super) harmless: bool,
}

impl AttributeStore {
    /// `tests/conftest.py:8`, for a store in `file`.
    pub(super) fn site(&self, file: &Path) -> String {
        format!(
            "{}:{}",
            file.display().to_string().replace('\\', "/"),
            self.line
        )
    }
}

/// Whether `import` binds the name `root`. `import pkg.calc` binds `pkg`, and
/// its facts keep the whole dotted name as the alias.
pub(super) fn binds_root(import: &PythonImport, root: &str) -> bool {
    import.alias == root
        || (import.source_module.is_empty()
            && import.alias == import.imported
            && import.alias.split('.').next() == Some(root))
}

/// `imports` and the names that `statements` import themselves, at any depth.
pub(super) fn with_own_imports<'a>(
    imports: &'a [PythonImport],
    statements: &[Stmt],
) -> Cow<'a, [PythonImport]> {
    let mut own = Vec::new();
    visit_statements(statements, &mut |stmt| {
        if matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)) {
            own.extend(collect_imports_from_statements(
                Path::new("conftest.py"),
                std::slice::from_ref(stmt),
            ));
        }
    });
    if own.is_empty() {
        return Cow::Borrowed(imports);
    }
    own.extend_from_slice(imports);
    Cow::Owned(own)
}

/// What the `as` parts of a `with` statement assign.
fn with_targets(items: &[WithItem]) -> Vec<&Expr> {
    items
        .iter()
        .filter_map(|item| item.optional_vars.as_deref())
        .collect()
}

/// The attribute stores among `statements`, and `text` with their targets
/// blanked when there are any. `text` starts at the byte `base` of `source`.
pub(super) fn without_attribute_stores(
    source: &str,
    text: &str,
    base: usize,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> (Vec<AttributeStore>, String) {
    let mut stores = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut read_target = |expr: &Expr| {
        let Expr::Attribute(attribute) = expr else {
            return;
        };
        let Some(target) = expr_full_name(expr) else {
            return;
        };
        let root = target.split('.').next().unwrap_or_default();
        let start = usize::from(attribute.range().start());
        let end = usize::from(attribute.range().end());
        // Two imports of one name to two objects leave the object unknown.
        let objects: BTreeSet<String> = imports
            .iter()
            .filter(|import| binds_root(import, root))
            .map(|import| match import.source_module.as_str() {
                // `import pkg.calc` binds `pkg`.
                "" if import.alias != root => root.to_string(),
                "" => import.imported.clone(),
                module => format!("{module}.{}", import.imported),
            })
            .collect();
        let [object] = objects.iter().collect::<Vec<_>>()[..] else {
            return;
        };
        let origin = format!("{object}{}", &target[root.len()..]);
        let (Some(from), Some(to), Some(before)) = (
            start.checked_sub(base),
            end.checked_sub(base),
            source.get(..start),
        ) else {
            return;
        };
        ranges.push((from, to));
        stores.push(AttributeStore {
            line: before.matches('\n').count() + 1,
            target,
            origin,
            harmless: false,
        });
    };
    visit_statements(statements, &mut |stmt| {
        let mut targets: Vec<&Expr> = match stmt {
            Stmt::Assign(assign) => assign.targets.iter().collect(),
            Stmt::AnnAssign(assign) if assign.value.is_some() => vec![&assign.target],
            Stmt::AugAssign(assign) => vec![&assign.target],
            Stmt::For(each) => vec![&each.target],
            Stmt::AsyncFor(each) => vec![&each.target],
            Stmt::With(with) => with_targets(&with.items),
            Stmt::AsyncWith(with) => with_targets(&with.items),
            _ => return,
        };
        while let Some(target) = targets.pop() {
            match target {
                Expr::Tuple(tuple) => targets.extend(&tuple.elts),
                Expr::List(list) => targets.extend(&list.elts),
                Expr::Starred(starred) => targets.push(&starred.value),
                _ => read_target(target),
            }
        }
    });
    if stores.is_empty() {
        return (stores, String::new());
    }
    let rest = text
        .char_indices()
        .map(|(index, ch)| {
            let blank = ch != '\n'
                && ranges
                    .iter()
                    .any(|(from, to)| *from <= index && index < *to);
            if blank { ' ' } else { ch }
        })
        .collect();
    (stores, rest)
}

/// Standard-library modules that neither the interpreter nor a test runner
/// needs to import, run or report a test.
const LIBRARY_MODULES: &[&str] = &[
    "ftplib",
    "getpass",
    "random",
    "secrets",
    "smtplib",
    "socket",
    "sqlite3",
    "ssl",
    "uuid",
    "webbrowser",
];

/// Mark the stores around each test that change no part of what imports, runs
/// and reports it. The others keep the limit, which still names their line.
pub(super) fn mark_harmless_stores(tests: &mut [PythonTest], owners: &[PythonOwner]) {
    if tests
        .iter()
        .all(|test| test.constant_rebinding.attribute_stores.is_empty())
    {
        return;
    }
    let mut modules: BTreeSet<String> = BTreeSet::new();
    let mut classes: BTreeSet<String> = BTreeSet::new();
    for owner in owners {
        let class = owner.qualified_name.split_once('.').map(|(class, _)| class);
        for module in owner_module_paths(&owner.file) {
            classes.extend(class.map(|class| format!("{module}.{class}")));
            modules.insert(module);
        }
        for module in &owner.class_reexport_modules {
            classes.extend(class.map(|class| format!("{module}.{class}")));
        }
    }
    for test in tests {
        // A class may inherit its runner from the class a store changes.
        let in_class = test.qualified_name.contains('.');
        let harmless = |store: &AttributeStore| {
            let Some((object, attribute)) = store.origin.rsplit_once('.') else {
                return false;
            };
            let standard = super::module_value::names_stdlib_module(object);
            // Their own repositories hold them as workspace modules.
            let runner = ["pytest", "_pytest", "pluggy"]
                .contains(&object.split('.').next().unwrap_or_default());
            (attribute == "__init__" || !attribute.starts_with("__"))
                && !attribute.starts_with("pytest_")
                && attribute != "runtest"
                && !runner
                && if standard {
                    LIBRARY_MODULES.contains(&object)
                } else {
                    modules.contains(object) || (!in_class && classes.contains(object))
                }
        };
        let stores = &mut test.constant_rebinding.attribute_stores;
        for (_, store) in stores.iter_mut() {
            store.harmless = harmless(store);
        }
    }
}
