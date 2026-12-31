//! Tests of a class whose unittest case base another module defines (#21496).
//!
//! Most Django projects write one base class for their tests
//! (`class WgerTestCase(TestCase)`) and extend it everywhere. Class
//! collection reads one file and knows a unittest case by six base names, so
//! `class StatsTest(WgerTestCase)` was no test class, and code its tests
//! check read as having no test.
//!
//! The work is split so that the stored facts depend on one file only:
//!
//! - the test's module collects the tests of each class that only an
//!   imported base can make a unittest case, and records where those bases
//!   come from (`owners_tests::classes_with_imported_bases`);
//! - this pass follows the bases through the workspace and adds the tests of
//!   each class that provably reaches a unittest case class.
//!
//! It fails closed. A module path must name one workspace file, a class must
//! be its module's only binding of the name, and a base outside the
//! workspace counts only when its name is one of the unittest case names or
//! its full path is in [`LIBRARY_CASES`]. Otherwise the class keeps its
//! earlier reading: no test.
//!
//! A project base can also replace `assertEqual` or `run`, and its setup hook
//! can skip the test or patch the code under test. The tests then relate to
//! the changed code but take a control, so they earn no credit.
//!
//! Known limits: `test*` methods the imported base itself defines are not
//! added to the class, and a base built by a call is not read.

use super::expr_full_name;
use super::mixin_run_hooks::{
    LOOKUP_NAMES, is_inert_base, module_may_change_the_run, replaces_a_runner_member,
};
use super::module_constants::{assigned_attribute_names, visit_exprs_in_statements};
use super::owners_tests::{import_source_module, names_unittest_case_base};
use super::source_facts::parse_module_result;
use super::test_activation::{binding_count, inherited_run_control};
use super::{PythonImport, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Bound on the classes and re-exports followed from one base.
const MAX_DEPTH: usize = 16;

/// Bound on the class statements read for one workspace.
const MAX_CLASSES: usize = 100_000;

/// Case classes of common libraries, by the paths projects import them from.
/// Each is a `unittest.TestCase` subclass that defines no `test*` member.
const LIBRARY_CASES: [&str; 11] = [
    "aiohttp.test_utils.AioHTTPTestCase",
    "channels.testing.ChannelsLiveServerTestCase",
    "oslotest.base.BaseTestCase",
    "rest_framework.test.APILiveServerTestCase",
    "rest_framework.test.APISimpleTestCase",
    "rest_framework.test.APITestCase",
    "rest_framework.test.APITransactionTestCase",
    "tornado.testing.AsyncHTTPSTestCase",
    "tornado.testing.AsyncHTTPTestCase",
    "tornado.testing.AsyncTestCase",
    "wagtail.test.utils.WagtailPageTestCase",
];

/// The hooks unittest and Django run before a test.
const HOOKS: [&str; 4] = ["setUp", "asyncSetUp", "setUpClass", "setUpTestData"];

/// A class only an imported base can make a unittest case.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ImportedBaseClass {
    pub(super) class: String,
    /// The dotted paths of its imported bases and of its local ancestors'
    /// (`tests.base.WgerTestCase`).
    pub(super) bases: Vec<String>,
}

/// What a test module offers this pass.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ImportedBaseTests {
    pub(super) classes: Vec<ImportedBaseClass>,
    /// The tests of those classes, read as unittest tests.
    pub(super) tests: Vec<PythonTest>,
}

/// The dotted path `name` (`WgerTestCase`, `base.WgerTestCase`) stands for in
/// a module with these top-level statements and imports, or `None` when its
/// first part is not bound exactly once, by a top-level import.
pub(super) fn imported_path(
    name: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> Option<String> {
    let first = name.split('.').next()?;
    if binding_count(statements, first) != 1 {
        return None;
    }
    imports.iter().find_map(|import| {
        let rest = name.strip_prefix(import.alias.as_str())?;
        if !rest.is_empty() && !rest.starts_with('.') || import.imported == "*" {
            return None;
        }
        Some(if import.source_module.is_empty() {
            format!("{}{rest}", import.imported)
        } else {
            format!("{}.{}{rest}", import.source_module, import.imported)
        })
    })
}

/// Append the tests of every class in `candidates` that reaches a unittest
/// case class. `candidates` is in the workspace's file order.
pub(super) fn attach_imported_base_tests(
    tests: &mut Vec<PythonTest>,
    candidates: Vec<(PathBuf, ImportedBaseTests)>,
    sources: &HashMap<PathBuf, String>,
) {
    let mut modules = Modules {
        sources,
        parsed: BTreeMap::new(),
        read: BTreeMap::new(),
        classes: 0,
    };
    for (file, candidate) in candidates {
        let mut cases: BTreeMap<String, Reading> = BTreeMap::new();
        for class in candidate.classes {
            let mut reading = Reading::default();
            for base in &class.bases {
                let read = modules.path(base, &file, 0);
                reading.join_base(read, is_inert_base(base));
            }
            if reading.is_case {
                cases.insert(class.class, reading);
            }
        }
        tests.extend(candidate.tests.into_iter().filter_map(|mut test| {
            let (class, _) = test.qualified_name.split_once('.')?;
            if cases.get(class)?.changes_the_run {
                test.activation_controls.push(inherited_run_control());
            }
            Some(test)
        }));
    }
}

/// What following a base established.
#[derive(Clone, Copy, Debug, Default)]
struct Reading {
    /// It is, or leads to, a unittest case class.
    is_case: bool,
    /// A class on the way may keep an assertion from failing the test.
    changes_the_run: bool,
    /// Its class statement is in the workspace and was read.
    is_project_class: bool,
}

impl Reading {
    /// Add what the next base in the class's list established. A base that
    /// ripr has not read may replace `assertEqual` for a case listed after it,
    /// not for one listed before.
    fn join_base(&mut self, base: Self, inert: bool) {
        self.changes_the_run |= base.changes_the_run
            || !(self.is_case || base.is_case || base.is_project_class || inert);
        self.is_case |= base.is_case;
    }
}

struct Module {
    statements: Vec<Stmt>,
    imports: Vec<PythonImport>,
    stars: Vec<String>,
}

struct Modules<'a> {
    sources: &'a HashMap<PathBuf, String>,
    parsed: BTreeMap<PathBuf, Option<Arc<Module>>>,
    /// The answer per class or re-export already followed.
    read: BTreeMap<(PathBuf, String), Reading>,
    /// Class statements read so far, against [`MAX_CLASSES`].
    classes: usize,
}

impl Modules<'_> {
    /// Follow a dotted path as a module next to `file` would import it.
    fn path(&mut self, path: &str, file: &Path, depth: usize) -> Reading {
        if depth > MAX_DEPTH {
            return Reading::default();
        }
        let parts: Vec<&str> = path.split('.').collect();
        for split in (1..parts.len()).rev() {
            match self.module_file(&parts[..split], file) {
                Found::One(module) => {
                    return self.member(&module, &parts[split..], depth + 1);
                }
                Found::Several => return Reading::default(),
                Found::None => {}
            }
        }
        Reading {
            is_case: LIBRARY_CASES.contains(&path) || names_unittest_case_base(path),
            ..Reading::default()
        }
    }

    /// The workspace file a module path names, read from the importing file's
    /// directory and every directory above it: a project's import root is
    /// often `src/` or a Django project folder.
    fn module_file(&self, parts: &[&str], file: &Path) -> Found {
        let relative: PathBuf = parts.iter().collect();
        let mut found = Found::None;
        for dir in file.ancestors().skip(1) {
            let stem = dir.join(&relative);
            for candidate in [stem.with_extension("py"), stem.join("__init__.py")] {
                if self.sources.contains_key(&candidate) {
                    match &found {
                        Found::None => found = Found::One(candidate),
                        _ => return Found::Several,
                    }
                }
            }
        }
        found
    }

    fn module(&mut self, file: &Path) -> Option<Arc<Module>> {
        if let Some(parsed) = self.parsed.get(file) {
            return parsed.clone();
        }
        let module = self.sources.get(file).and_then(|source| {
            let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
                return None;
            };
            let stars = module
                .body
                .iter()
                .filter_map(|stmt| match stmt {
                    Stmt::ImportFrom(import)
                        if import.names.iter().any(|name| name.name.as_str() == "*") =>
                    {
                        Some(import_source_module(file, import))
                    }
                    _ => None,
                })
                .collect();
            Some(Arc::new(Module {
                imports: super::owners_tests::collect_imports_from_statements(file, &module.body),
                stars,
                statements: module.body,
            }))
        });
        self.parsed.insert(file.to_path_buf(), module.clone());
        module
    }

    /// Follow `name` (`TestCase`, `ViewTestCases.ListViewTestCase`) in `file`.
    fn member(&mut self, file: &Path, name: &[&str], depth: usize) -> Reading {
        let Some(first) = name.first().filter(|_| depth <= MAX_DEPTH) else {
            return Reading::default();
        };
        let key = (file.to_path_buf(), name.join("."));
        if let Some(reading) = self.read.get(&key) {
            return *reading;
        }
        // A cycle reads as no case.
        self.read.insert(key.clone(), Reading::default());
        let reading = self.module(file).map_or_else(Reading::default, |module| {
            if let Some(class) = only_class(&module.statements, first) {
                return self.class(file, &module, &[], class, &name[1..], depth);
            }
            if let Some(path) = imported_path(&key.1, &module.statements, &module.imports) {
                return self.path(&path, file, depth + 1);
            }
            if binding_count(&module.statements, first) != 0 {
                return Reading::default();
            }
            // `from .base import *` in a package's `__init__.py`.
            module
                .stars
                .iter()
                .map(|star| self.path(&format!("{star}.{}", key.1), file, depth + 1))
                .find(|reading| reading.is_case)
                .unwrap_or_default()
        });
        self.read.insert(key, reading);
        reading
    }

    /// Read `class`, or the class `nested` names inside it. `scope` holds the
    /// class bodies around it, the nearest first: a base of a nested class is
    /// looked up in the nearest body and then in the module.
    fn class(
        &mut self,
        file: &Path,
        module: &Arc<Module>,
        scope: &[Stmt],
        class: &ast::StmtClassDef,
        nested: &[&str],
        depth: usize,
    ) -> Reading {
        self.classes += 1;
        if depth > MAX_DEPTH || self.classes > MAX_CLASSES {
            return Reading::default();
        }
        if let Some((name, rest)) = nested.split_first() {
            return only_class(&class.body, name).map_or_else(Reading::default, |inner| {
                self.class(file, module, &class.body, inner, rest, depth + 1)
            });
        }
        let mut reading = Reading {
            is_case: false,
            is_project_class: true,
            changes_the_run: !class.keywords.is_empty()
                || !class
                    .decorator_list
                    .iter()
                    .all(|decorator| only_changes_settings(decorator, &module.imports))
                || changed_after(class, &module.statements)
                || self
                    .sources
                    .get(file)
                    .is_none_or(|source| changes_the_run(class, source)),
        };
        for base in &class.bases {
            let generic = match base {
                Expr::Subscript(generic) => generic.value.as_ref(),
                other => other,
            };
            let name = expr_full_name(generic);
            let inert = name
                .as_deref()
                .is_some_and(|name| name == "object" || is_inert_base(name));
            let read = name.map_or_else(Reading::default, |name| {
                let sibling = only_class(scope, &name).filter(|other| !std::ptr::eq(*other, class));
                match sibling {
                    Some(sibling) => self.class(file, module, scope, sibling, &[], depth + 1),
                    None => self.base(file, module, &name, depth),
                }
            });
            reading.join_base(read, inert);
        }
        reading
    }

    fn base(&mut self, file: &Path, module: &Module, name: &str, depth: usize) -> Reading {
        let parts: Vec<&str> = name.split('.').collect();
        if binding_count(&module.statements, parts[0]) == 0 && module.stars.is_empty() {
            return Reading::default();
        }
        self.member(file, &parts, depth + 1)
    }
}

enum Found {
    None,
    One(PathBuf),
    Several,
}

/// The class statement that is the one binding of `name` in `statements`.
fn only_class<'s>(statements: &'s [Stmt], name: &str) -> Option<&'s ast::StmtClassDef> {
    let class = statements.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    })?;
    (binding_count(statements, name) == 1).then_some(class)
}

/// Django's class decorators that change settings or labels, not what runs.
fn only_changes_settings(decorator: &Expr, imports: &[PythonImport]) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    let Expr::Name(name) = call.func.as_ref() else {
        return false;
    };
    let name = name.id.as_str();
    matches!(name, "override_settings" | "modify_settings" | "tag")
        && imports.iter().any(|import| {
            import.alias == name
                && matches!(
                    import.source_module.as_str(),
                    "django.test" | "django.test.utils"
                )
        })
}

/// Whether a statement of the module other than a `def` or `class` names the
/// class or a unittest case class: `ProjectCase.assertEqual = check`,
/// `unittest.TestCase.assertEqual = check`, or a call that takes one.
fn changed_after(class: &ast::StmtClassDef, statements: &[Stmt]) -> bool {
    statements
        .iter()
        .filter(|stmt| {
            !matches!(
                stmt,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            )
        })
        .any(|stmt| {
            let stmt = std::slice::from_ref(stmt);
            let mut names_a_case = false;
            visit_exprs_in_statements(stmt, &mut |expr| {
                names_a_case |= matches!(expr, Expr::Name(_) | Expr::Attribute(_))
                    && expr_full_name(expr).is_some_and(|name| names_unittest_case_base(&name));
            });
            names_a_case || module_may_change_the_run(stmt, &[class.name.as_str()])
        })
}

/// Whether a `pytestmark` value holds only marks that leave a test running as
/// it is: `pytest.mark.django_db`, or a list of such marks.
fn marks_leave_the_run_alone(value: &Expr) -> bool {
    match value {
        Expr::List(list) => list.elts.iter().all(marks_leave_the_run_alone),
        Expr::Tuple(tuple) => tuple.elts.iter().all(marks_leave_the_run_alone),
        Expr::Call(call) => marks_leave_the_run_alone(&call.func),
        other => expr_full_name(other)
            .as_deref()
            .and_then(|name| name.strip_prefix("pytest.mark."))
            .is_some_and(|mark| !matches!(mark, "skip" | "skipif" | "xfail" | "usefixtures")),
    }
}

/// Whether a decorator makes a method a pytest fixture, which can run before
/// each test without being named by it.
fn is_fixture(decorator: &Expr) -> bool {
    let callee = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    expr_full_name(callee).is_some_and(|name| name.ends_with("fixture"))
}

/// Whether a method takes a value that may come from a fixture this read does
/// not follow, such as a project fixture that patches the changed code.
fn takes_another_fixture(arguments: &ast::Arguments) -> bool {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .any(|argument| {
            !matches!(
                argument.def.arg.as_str(),
                "self" | "cls" | "request" | "db" | "tmp_path" | "capsys" | "caplog"
            )
        })
}

/// Whether a project base replaces an assertion or `run`, marks its tests as
/// skipped, chooses what the runner finds, or has a setup hook or a fixture
/// that can skip the test or put a stand-in where the changed code was. A statement in the
/// class body that this read does not model (`if`, a call) may do any of these.
fn changes_the_run(class: &ast::StmtClassDef, source: &str) -> bool {
    let replaces = |name: &str| {
        replaces_a_runner_member(name)
            || LOOKUP_NAMES.contains(&name)
            || matches!(name, "__unittest_skip__" | "__test__" | "pytestmark")
            || HOOKS.contains(&name)
    };
    let is_classmethod =
        |decorator: &Expr| expr_full_name(decorator).as_deref() == Some("classmethod");
    let method = |name: &str,
                  decorators: &[Expr],
                  arguments: &ast::Arguments,
                  body: &[Stmt],
                  stmt: &Stmt| {
        let hook = HOOKS.contains(&name);
        let fixture = decorators.iter().any(is_fixture);
        let hook_changes = || {
            source
                .get(std::ops::Range::<usize>::from(stmt.range()))
                .is_none_or(|text| {
                    [
                        "skip",
                        "Skip",
                        "patch",
                        "setattr",
                        "__dict__",
                        "addTypeEqualityFunc",
                    ]
                    .iter()
                    .any(|word| text.contains(word))
                })
        };
        (replaces(name) && !hook)
            || (hook && (hook_changes() || !decorators.iter().all(is_classmethod)))
            || (fixture && (hook_changes() || takes_another_fixture(arguments)))
            || assigned_attribute_names(body)
                .iter()
                .any(|attribute| replaces(attribute))
    };
    let binds = |target: &Expr| !matches!(target, Expr::Name(name) if !replaces(name.id.as_str()));
    class.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) => method(
            function.name.as_str(),
            &function.decorator_list,
            &function.args,
            &function.body,
            stmt,
        ),
        Stmt::AsyncFunctionDef(function) => method(
            function.name.as_str(),
            &function.decorator_list,
            &function.args,
            &function.body,
            stmt,
        ),
        Stmt::Assign(assign) => {
            let marks = matches!(assign.targets.as_slice(), [Expr::Name(name)]
                if name.id.as_str() == "pytestmark")
                && marks_leave_the_run_alone(&assign.value);
            !marks && assign.targets.iter().any(binds)
        }
        Stmt::AnnAssign(assign) => assign.value.is_some() && binds(&assign.target),
        Stmt::ClassDef(_) | Stmt::Pass(_) => false,
        Stmt::Expr(expr) => !matches!(expr.value.as_ref(), Expr::Constant(_)),
        _ => true,
    })
}

/// The bases collection should take for unittest cases, and the classes whose
/// tests it should then keep.
#[derive(Clone, Debug, Default)]
pub(super) struct AssumedCases {
    pub(super) bases: BTreeSet<String>,
    pub(super) classes: BTreeSet<String>,
}
