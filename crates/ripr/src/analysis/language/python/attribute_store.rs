//! Attribute stores in code that runs around a test (#20401).
//!
//! A `conftest.py` that does `sqlite3.connect = logging_connect` replaces
//! `sqlite3.connect` for every test below it, but it does not replace a
//! function that never calls it. This read records which attributes such code
//! stores, when it substitutes in no other way, so the `mocked_module` limit
//! can ask whether the owner can reach one of them
//! (`unrelated_patch::StoreReach`).
//!
//! Every assigned `Imported.attr` is read, alone, in a tuple, in a chain or
//! annotated, as the target of a `for` or a `with`, also when the code imports
//! the name itself (#21099). Every store is blanked from the text and the
//! caller's own substitution test runs on the rest, so a form this read does
//! not know keeps the limit.
//!
//! A store can also decide whether the test runs at all: a fixture may skip
//! on what `sqlite3.connect` returns. [`read_alone`] says whether the file
//! holds nothing that could read the stored attribute.

mod alone;

pub(super) use alone::{Alone, loud_imports, read_alone};

use super::PythonImport;
use super::expr_full_name;
use super::module_constants::visit_statements;
use super::owners_tests::collect_imports_from_statements;
use rustpython_parser::ast::{Expr, Ranged, Stmt, WithItem};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One `target = value` that replaces an attribute of an imported name.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AttributeStore {
    /// As the file writes it: `sqlite3.connect`.
    pub(super) target: String,
    /// The target with its import spelled out: `sqlite_utils.db.Database.close`
    /// for `Database.close` after `from sqlite_utils.db import Database`.
    pub(super) origin: String,
    pub(super) line: usize,
    /// Made by a helper that the setup code calls (#22845).
    #[serde(default)]
    pub(super) in_helper: bool,
}

/// The attribute stores of the fixtures, hooks and setup code one test runs
/// under, with the files they are in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct AroundStores {
    /// Stores the line read of `fixture_substitution.rs` sees. They withhold
    /// the test's credit unless every one is known to be out of reach.
    pub(super) plain: Vec<(PathBuf, AttributeStore)>,
    /// Stores only the syntax read sees (#21099). They withhold the credit
    /// when the owner may reach one.
    pub(super) indirect: Vec<(PathBuf, AttributeStore)>,
    /// What the test's file imports beside the known library modules, when
    /// nothing around the test can read a stored attribute ([`read_alone`]).
    pub(super) alone: Option<Vec<String>>,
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
fn binds_root(import: &PythonImport, root: &str) -> bool {
    import.alias == root
        || (import.source_module.is_empty()
            && import.alias == import.imported
            && import.alias.split('.').next() == Some(root))
}

/// What `target` (`calc.price`) may name once the import of its first part is
/// spelled out. Two imports of one name to two objects may store on either.
pub(super) fn origins(imports: &[PythonImport], target: &str) -> BTreeSet<String> {
    let root = target.split('.').next().unwrap_or_default();
    imports
        .iter()
        .filter(|import| binds_root(import, root))
        .map(|import| match import.source_module.as_str() {
            // `import pkg.calc` binds `pkg`.
            "" if import.alias != root => root.to_string(),
            "" => import.imported.clone(),
            module => format!("{module}.{}", import.imported),
        })
        .map(|object| format!("{object}{}", &target[root.len()..]))
        .collect()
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
        let start = usize::from(attribute.range().start());
        let end = usize::from(attribute.range().end());
        let origins = origins(imports, &target);
        if origins.is_empty() {
            return;
        }
        let (Some(from), Some(to), Some(before)) = (
            start.checked_sub(base),
            end.checked_sub(base),
            source.get(..start),
        ) else {
            return;
        };
        ranges.push((from, to));
        let line = before.matches('\n').count() + 1;
        stores.extend(origins.into_iter().map(|origin| AttributeStore {
            target: target.clone(),
            origin,
            line,
            in_helper: false,
        }));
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
