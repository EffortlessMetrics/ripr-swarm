//! Tests that something outside their own body may end or wrap (#20409).
//!
//! ```python
//! @pytest.fixture(autouse=True)
//! def only_on_windows():
//!     if sys.platform != "win32":
//!         pytest.skip("Windows only")
//! ```
//!
//! A test for a definition that exists on one platform often has its guard one
//! step away: in `setUp`, a fixture, a `conftest.py`, a helper, or a skip at
//! the top of the file. It is then skipped with any body of the definition, so
//! `missing_name.rs` must not count it.
//!
//! The rule is closed. A test counts only when no file that can run code for
//! it uses a name that contains `skip`, `xfail` or `require`, apart from the
//! skip marks the activation reader judges by themselves, and when neither the
//! test nor its class has a decorator that is not a mark. The files are the
//! test's module, the `conftest.py` files above it, and every workspace module
//! those import, transitively, that can reach a test framework.

use super::super::fixtures::{FixtureSideEffects, ModuleFiles, conftest_chain};
use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::{ConditionalDefinition, binding_name};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Sets `may_be_skipped` on every test that spells the name of an owner in
/// `file` that may not be defined.
pub(in super::super) fn mark_tests_that_may_be_skipped(
    tests: &mut [PythonTest],
    owners: &[PythonOwner],
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    side_by_file: &BTreeMap<PathBuf, FixtureSideEffects>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
) {
    let names: BTreeSet<String> = owners
        .iter()
        .filter(|owner| owner.file == file && owner.conditional == ConditionalDefinition::Sole)
        .map(binding_name)
        .collect();
    if names.is_empty() {
        return;
    }
    let mut scopes = Scopes {
        sources,
        side_by_file,
        module_files: ModuleFiles::new(side_by_file),
        read: BTreeMap::new(),
        ends: BTreeMap::new(),
    };
    for test in tests.iter_mut().filter(|test| {
        names
            .iter()
            .any(|name| test.body_text.contains(name.as_str()))
    }) {
        test.may_be_skipped = [&test.file, test.collected_file()]
            .into_iter()
            .any(|file| scopes.may_end(file, &mut is_unreadable_conftest))
            || scopes.wraps(&test.file, &test.qualified_name);
    }
}

struct Scopes<'a> {
    sources: &'a HashMap<PathBuf, String>,
    side_by_file: &'a BTreeMap<PathBuf, FixtureSideEffects>,
    module_files: ModuleFiles<'a>,
    /// What each file holds.
    read: BTreeMap<PathBuf, Skips>,
    /// Whether anything in a test module's scope can end its tests.
    ends: BTreeMap<PathBuf, bool>,
}

impl Scopes<'_> {
    fn may_end(
        &mut self,
        file: &Path,
        is_unreadable_conftest: &mut impl FnMut(&Path) -> bool,
    ) -> bool {
        if let Some(known) = self.ends.get(file) {
            return *known;
        }
        let scope: BTreeSet<PathBuf> = std::iter::once(file.to_path_buf())
            .chain(conftest_chain(file))
            .collect();
        let mut ends = scope
            .iter()
            .any(|conftest| conftest != file && is_unreadable_conftest(conftest));
        let mut pending: Vec<PathBuf> = scope.iter().cloned().collect();
        let mut seen = scope.clone();
        while !ends && let Some(next) = pending.pop() {
            let judged = scope.contains(&next)
                || self
                    .sources
                    .get(&next)
                    .is_some_and(|source| reaches_a_test_framework(source));
            ends = judged && self.skips(&next).anywhere;
            // A module without a framework's name may still pass on a helper
            // of one that has it.
            let Some(side) = self.side_by_file.get(&next) else {
                continue;
            };
            for module in &side.imported_modules {
                for &imported in self.module_files.files(module) {
                    if seen.insert(imported.clone()) {
                        pending.push(imported.clone());
                    }
                }
            }
        }
        self.ends.insert(file.to_path_buf(), ends);
        ends
    }

    /// Whether the test or a class around it has a decorator that may run the
    /// test in its own way.
    fn wraps(&mut self, file: &Path, qualified_name: &str) -> bool {
        let wrapped = &self.skips(file).wrapped;
        qualified_name
            .split(['.', ':'])
            .any(|part| wrapped.contains(part))
    }

    fn skips(&mut self, file: &Path) -> &Skips {
        let sources = self.sources;
        self.read
            .entry(file.to_path_buf())
            .or_insert_with(|| match sources.get(file) {
                Some(source) => Skips::of(file, source),
                None => Skips::default(),
            })
    }
}

/// A module that names none of these can neither raise a framework's skip nor
/// call a test case's. A product module's own `skip_blank` is not one.
fn reaches_a_test_framework(source: &str) -> bool {
    ["pytest", "unittest", "testtools", "SkipTest", "skipTest"]
        .iter()
        .any(|word| source.contains(word))
}

#[derive(Default)]
struct Skips {
    /// A name that can end a test is used somewhere in the file.
    anywhere: bool,
    /// Functions and classes with a decorator that is not a mark.
    wrapped: BTreeSet<String>,
}

impl Skips {
    fn of(file: &Path, source: &str) -> Self {
        let Ok(ast::Mod::Module(module)) = parse_module_result(file, source) else {
            return Self {
                anywhere: true,
                wrapped: BTreeSet::new(),
            };
        };
        let mut skips = Self::default();
        // Marks held in a module name: `win = pytest.mark.skipif(...)`.
        let mut held: BTreeSet<&str> = BTreeSet::new();
        let mut marks: Vec<TextRange> = Vec::new();
        for stmt in &module.body {
            let Stmt::Assign(assign) = stmt else {
                continue;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                continue;
            };
            let values = match assign.value.as_ref() {
                Expr::List(list) if target.id.as_str() == "pytestmark" => list.elts.as_slice(),
                Expr::Tuple(tuple) if target.id.as_str() == "pytestmark" => tuple.elts.as_slice(),
                value => std::slice::from_ref(value),
            };
            if values.iter().all(is_mark) {
                held.insert(target.id.as_str());
                marks.push(assign.range());
            }
        }
        visit_statements(&module.body, &mut |stmt| {
            let (name, decorators) = match stmt {
                Stmt::FunctionDef(def) => (def.name.as_str(), &def.decorator_list),
                Stmt::AsyncFunctionDef(def) => (def.name.as_str(), &def.decorator_list),
                Stmt::ClassDef(def) => (def.name.as_str(), &def.decorator_list),
                Stmt::ImportFrom(import) => {
                    // `from pytest import skip as stop`: only the import
                    // still says what `stop` does.
                    skips.anywhere |= import.names.iter().any(|alias| {
                        alias
                            .asname
                            .as_ref()
                            .is_some_and(|local| ends_a_test(&alias.name) && !ends_a_test(local))
                    });
                    return;
                }
                _ => return,
            };
            for decorator in decorators {
                let is_held =
                    matches!(decorator, Expr::Name(name) if held.contains(name.id.as_str()));
                if is_held || is_skip_mark(decorator) {
                    marks.push(decorator.range());
                } else if !is_mark(decorator) {
                    skips.wrapped.insert(name.to_string());
                }
            }
        });
        visit_exprs_in_statements(&module.body, &mut |expr| {
            let used = match expr {
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    // A plugin named in a string is not read.
                    ends_a_test(name) || held.contains(name) || name == "pytest_plugins"
                }
                Expr::Attribute(attribute) => ends_a_test(&attribute.attr),
                _ => false,
            };
            skips.anywhere |= used && !marks.iter().any(|mark| mark.contains_range(expr.range()));
        });
        skips
    }
}

fn ends_a_test(name: &str) -> bool {
    let name = name.to_lowercase();
    ["skip", "xfail", "require"]
        .iter()
        .any(|word| name.contains(word))
}

fn callee(decorator: &Expr) -> Option<String> {
    match decorator {
        Expr::Call(call) => expr_full_name(&call.func),
        other => expr_full_name(other),
    }
}

/// A pytest mark, or a unittest skip decorator.
fn is_mark(decorator: &Expr) -> bool {
    is_skip_mark(decorator)
        || callee(decorator)
            .is_some_and(|name| name.starts_with("pytest.mark.") || name.starts_with("mark."))
}

/// A decorator the activation reader judges on the test it stands on.
fn is_skip_mark(decorator: &Expr) -> bool {
    callee(decorator).is_some_and(|name| {
        matches!(
            name.strip_prefix("pytest.").unwrap_or(&name),
            "mark.skip" | "mark.skipif" | "mark.xfail"
        ) || matches!(
            name.strip_prefix("unittest.").unwrap_or(&name),
            "skip" | "skipIf" | "skipUnless" | "expectedFailure"
        )
    })
}

#[cfg(test)]
mod tests;
