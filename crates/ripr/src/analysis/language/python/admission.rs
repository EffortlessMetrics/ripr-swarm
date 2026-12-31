//! Whether RIPR can honestly say a Python test has no assertion (#5571).
//!
//! An empty `PythonTest::assertions` vector only means the oracle extractor
//! recognized nothing. That is a weaker fact than "this test asserts nothing":
//! a custom or imported helper, a same-module wrapper, a fixture, a setup
//! hook, an `assert` inside a nested function, or a dynamic call can all
//! check behavior the extractor does not model. A later related-test miss
//! (`no_assertion`, #5491) may only be claimed from
//! [`PythonAssertionAdmission::NoAssertionLike`], so this scan is
//! fail-closed. Every callee must resolve to something known not to assert:
//! a built-in, a name imported from a non-test module, a method on a value
//! the test itself bound, or a pytest built-in fixture. Anything else (an
//! unknown global, a same-module function or class, a `self.` method, a
//! test-support import, a dynamic callee) makes the state
//! [`PythonAssertionAdmission::Unresolved`].
//!
//! A file the parser refuses yields no `PythonTest` at all, so an extracted
//! test is never "partially extracted": the parse-limited state is carried by
//! the absence of the row and the file's `unsupported_syntax` limitation, not
//! by a value here.
//!
//! This scan sees one file. Behavior that pytest installs from outside the
//! test file is handled by the workspace pass instead: a `conftest.py` on the
//! test's directory chain that declares an autouse fixture, a
//! `pytest_runtest_*` hook or `pytest_plugins` withholds
//! `NoAssertionLike` from every test in its scope (`fixtures.rs`, #6657).
//! `pytest_plugins` in the test file itself does the same here.
//!
//! Known blind spots: a helper imported by bare name from a sibling module
//! that pytest's rootdir insertion makes importable (`from utils import
//! run_case` beside the test), a `conftest.py` that overrides a built-in
//! fixture such as `tmp_path`, a plugin registered dynamically
//! (`config.pluginmanager.register`), and a plugin installed by entry point
//! can still fail a `NoAssertionLike` test, as can pytest configuration
//! outside any conftest (`-p` or `usefixtures` in an ini file's `addopts`)
//! (#6657). A conftest that imports names from outside a short list of pytest
//! and standard-library modules (they may be an autouse fixture or hook),
//! star-imports, aliases a hook or the fixture decorator, aliases an external
//! fixture by assignment, or builds an autouse-fixture factory is tainted.
//! Not seen: setup installed through `globals()` or other runtime registration,
//! `@pytest.hookimpl(specname=...)` on a differently named function, an
//! autouse fixture imported into the test module itself, and aliases built
//! through a tuple, `or` expression or call (`fx = getattr(pytest, "fixture")`). A module imported from
//! the test file's own directory or below is treated as test support; for a
//! test file at the repository root, a relative import is treated as test
//! support by alias. A `no_assertion` miss must account for the rest before
//! it is emitted.
//!
//! Test activation (skip / xfail / expected failure, #5389) is a separate
//! fact and is not folded into this state.

use super::expr_full_name;
use super::{PythonAssertion, PythonImport, PythonOracleShape};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Assertion admission for one extracted Python test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum PythonAssertionAdmission {
    /// The extractor recognized at least one assertion or observer it can
    /// grade (anything other than an unknown custom helper).
    Recognized,
    /// The whole test was walked and nothing assertion-like exists: every
    /// callee resolves to something known not to assert, and no fixture,
    /// decorator, base class or setup hook could assert around it.
    NoAssertionLike,
    /// Something assertion-like is present that RIPR cannot admit or resolve.
    Unresolved,
}

impl PythonAssertionAdmission {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Recognized => "recognized_assertion_present",
            Self::NoAssertionLike => "extraction_complete_no_assertion",
            Self::Unresolved => "assertion_like_present_but_unresolved",
        }
    }
}

/// Module-wide facts the per-test scan needs.
#[derive(Clone, Debug, Default)]
pub(super) struct PythonAdmissionContext {
    /// Every function, method and class name defined in the file, tests
    /// included. A test that calls or references one may assert through it.
    defined_names: BTreeSet<String>,
    /// Classes whose bases or keywords RIPR cannot see into (an imported
    /// base, a metaclass): inherited setup hooks may assert.
    opaque_classes: BTreeSet<String>,
    /// An autouse fixture, or a `pytestmark` that applies `usefixtures` or
    /// `filterwarnings` (which can turn a warning into a failure).
    has_implicit_fixture: bool,
    /// A setup or teardown hook (`setUp`, `teardown_method`, `setup_module`,
    /// ...) in this file whose body is assertion-like. The runner calls it
    /// around tests without the test naming it.
    has_assertion_like_lifecycle: bool,
    /// A module-level statement outside any definition that can fail or
    /// reconfigure the run at import (`warnings.filterwarnings("error")`,
    /// `pytest.skip(..., allow_module_level=True)`, `pytest.importorskip`, a
    /// module-level `assert` or `raise`, a call RIPR cannot resolve), or a
    /// star import that may bring an autouse fixture or hook into the module.
    has_module_effect: bool,
    /// The dotted directory of the file (see `TestScope::module_dir`).
    module_dir: String,
    /// Class-base spellings known to be unittest's own test classes.
    safe_bases: BTreeSet<String>,
    /// A `pytest_runtest_*` (or `pytest_pyfunc_call` / fixture-setup) hook,
    /// at any depth. In a `conftest.py` it runs around every test in scope
    /// and can assert; it only matters there (#6657).
    has_runtest_hook: bool,
    /// A `pytest_plugins = [...]` declaration: it loads plugin modules whose
    /// hooks and autouse fixtures RIPR cannot read (#6657).
    has_plugins: bool,
    /// A conftest star import, hook-named import or autouse-fixture factory:
    /// it may re-export implicit setup defined elsewhere. Read only for
    /// `conftest_installs_implicit_setup`.
    has_conftest_reexport: bool,
    /// Aliases bound by a relative import, tracked only for a test file at
    /// the repository root (empty `module_dir`), where the resolved source
    /// module carries no directory prefix to recognise as test support.
    root_relative_aliases: BTreeSet<String>,
    /// Module defs that run one callable inside a `try` whose handlers
    /// provably swallow its `AssertionError` (#13723).
    swallowers: BTreeSet<String>,
    /// Module defs whose whole body is plain `assert` statements over their
    /// parameters, so a swallowing wrapper discards every failure they raise.
    assert_only: BTreeSet<String>,
}

impl PythonAdmissionContext {
    /// Adds the module's swallowing wrappers and assert-only helpers, which
    /// need the source text that `of_module` does not take.
    pub(super) fn with_swallowing_wrappers(
        mut self,
        source: &str,
        statements: &[Stmt],
        imports: &[PythonImport],
    ) -> Self {
        (self.swallowers, self.assert_only) =
            super::helper_assertions::swallowing_wrappers(source, statements, imports);
        self
    }

    pub(super) fn of_module(
        statements: &[Stmt],
        imports: &[PythonImport],
        module_dir: &str,
    ) -> Self {
        let mut context = Self {
            module_dir: module_dir.to_string(),
            ..Self::default()
        };
        context.safe_bases = safe_base_spellings(imports);
        if module_dir.is_empty() {
            relative_import_aliases(statements, &mut context.root_relative_aliases);
        }
        let mut lifecycle_bodies = Vec::new();
        context.collect(statements, &mut lifecycle_bodies);
        context.taint_module_bindings(statements, imports);
        // Defined names are complete only after the whole module is seen.
        context.has_assertion_like_lifecycle = lifecycle_bodies.iter().any(|body| {
            let scope = TestScope::of_body(module_dir, &[], body, None);
            let mut scan = BodyScan {
                context: &context,
                imports,
                scope: &scope,
                assertion_like: false,
            };
            scan.statements(body);
            scan.assertion_like
        });
        let module_scope = TestScope::of_body(module_dir, &[], &[], None);
        let top_level: Vec<Stmt> = statements
            .iter()
            .filter(|stmt| {
                !matches!(
                    stmt,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                )
            })
            .cloned()
            .collect();
        let mut module_scan = BodyScan {
            context: &context,
            imports,
            scope: &module_scope,
            assertion_like: false,
        };
        module_scan.statements(&top_level);
        context.has_module_effect = module_scan.assertion_like
            || imports
                .iter()
                .any(|import| import.alias == "*" || import.imported == "*");
        context
    }

    /// A module global bound from a same-module helper or a test-support
    /// import (`HANDLERS = [verify_one]`, `CASES = [Case(1)]`) carries that
    /// callable into any test that reads it, so it is treated like a defined
    /// name. Repeated until no new binding is tainted, for chains of globals.
    fn taint_module_bindings(&mut self, statements: &[Stmt], imports: &[PythonImport]) {
        let mut bindings = Vec::new();
        let mut registries = Vec::new();
        module_bindings(statements, &mut bindings, &mut registries);
        // A plain-name decorator defined in this module can store what it
        // decorates in a global (`def register(f): HANDLERS.append(f)`).
        let mut functions: BTreeMap<String, Vec<&ast::StmtFunctionDef>> = BTreeMap::new();
        module_function_defs(statements, &mut functions);
        let mut decorators = BTreeSet::new();
        plain_decorator_names(statements, &mut decorators);
        for decorator in &decorators {
            // Every same-name definition is examined: a later redefinition
            // must not hide the one that stored the decorated callable.
            for function in functions.get(decorator).into_iter().flatten() {
                registering_roots(function, &mut registries);
            }
        }
        // `@HANDLERS.append` or `HANDLERS.append(verify)` registers a
        // same-module callable in a global without assigning it.
        self.defined_names.extend(
            registries
                .into_iter()
                .filter(|root| !imports.iter().any(|import| &import.alias == root)),
        );
        let scope = TestScope::of_body(&self.module_dir, &[], &[], None);
        loop {
            let tainted: Vec<String> = bindings
                .iter()
                .filter(|(targets, value)| {
                    targets
                        .iter()
                        .any(|target| !self.defined_names.contains(target))
                        && {
                            let mut scan = BodyScan {
                                context: self,
                                imports,
                                scope: &scope,
                                assertion_like: false,
                            };
                            scan.expr(value);
                            scan.assertion_like
                        }
                })
                .flat_map(|(targets, _)| targets.iter().cloned())
                .collect();
            let before = self.defined_names.len();
            self.defined_names.extend(tainted);
            if self.defined_names.len() == before {
                break;
            }
        }
    }

    fn collect<'s>(&mut self, statements: &'s [Stmt], lifecycle: &mut Vec<&'s [Stmt]>) {
        for stmt in statements {
            match stmt {
                Stmt::FunctionDef(function) => {
                    self.note_function(function.name.as_str(), &function.decorator_list);
                    if LIFECYCLE_HOOKS.contains(&function.name.as_str()) {
                        lifecycle.push(&function.body);
                    }
                }
                Stmt::AsyncFunctionDef(function) => {
                    self.note_function(function.name.as_str(), &function.decorator_list);
                    if LIFECYCLE_HOOKS.contains(&function.name.as_str()) {
                        lifecycle.push(&function.body);
                    }
                }
                Stmt::ClassDef(class) => {
                    self.defined_names.insert(class.name.to_string());
                    let opaque_base = class.bases.iter().any(|base| {
                        !expr_full_name(base).is_some_and(|name| self.safe_bases.contains(&name))
                    });
                    // A class decorator can rewrite or wrap every test
                    // method, so its tests are never extraction-complete.
                    let opaque_decorator = !class.decorator_list.is_empty();
                    if opaque_base || opaque_decorator || !class.keywords.is_empty() {
                        self.opaque_classes.insert(class.name.to_string());
                    }
                    // Class attributes (`checker = ApiChecker()`) run at
                    // class creation and are reached through `self.`, so
                    // they are scanned like setup hooks.
                    lifecycle.extend(
                        class
                            .body
                            .iter()
                            .filter(|stmt| {
                                !matches!(
                                    stmt,
                                    Stmt::FunctionDef(_)
                                        | Stmt::AsyncFunctionDef(_)
                                        | Stmt::ClassDef(_)
                                )
                            })
                            .map(std::slice::from_ref),
                    );
                    for member in &class.body {
                        let (name, body) = match member {
                            Stmt::FunctionDef(function) => {
                                (function.name.as_str(), &function.body)
                            }
                            Stmt::AsyncFunctionDef(function) => {
                                (function.name.as_str(), &function.body)
                            }
                            _ => continue,
                        };
                        if CLASS_LIFECYCLE_HOOKS.contains(&name) {
                            lifecycle.push(body);
                        }
                    }
                    self.collect(&class.body, lifecycle);
                }
                Stmt::Assign(assign)
                    if assign.targets.iter().any(|target| {
                        matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark")
                    }) && applies_implicit_mark(&assign.value) =>
                {
                    self.has_implicit_fixture = true;
                }
                Stmt::Assign(assign) if assign.targets.iter().any(is_pytest_plugins_target) => {
                    self.has_plugins = true;
                }
                // `autouse_fix = pytest.fixture(autouse=True)` or a hook alias
                // (`pytest_runtest_call = other.hook`) is a later decorator or
                // hook the def-based scan does not see.
                Stmt::Assign(assign)
                    if builds_autouse_fixture(&assign.value)
                        || is_alias_value(&assign.value)
                        || assign.targets.iter().any(is_runtest_hook_target) =>
                {
                    self.has_conftest_reexport = true;
                }
                Stmt::ImportFrom(import)
                    if import.level.is_some_and(|level| level.to_u32() > 0)
                        || !import
                            .module
                            .as_ref()
                            .is_some_and(|module| is_inert_import_module(module.as_str()))
                        || import.names.iter().any(|alias| {
                            alias.name.as_str() == "*"
                                || is_runtest_hook_name(alias.name.as_str())
                                || alias
                                    .asname
                                    .as_ref()
                                    .is_some_and(|name| is_runtest_hook_name(name.as_str()))
                                || (alias.asname.is_some()
                                    && matches!(
                                        alias.name.as_str(),
                                        "fixture" | "yield_fixture"
                                    ))
                        }) =>
                {
                    self.has_conftest_reexport = true;
                }
                Stmt::AnnAssign(assign) if is_pytest_plugins_target(&assign.target) => {
                    self.has_plugins = true;
                }
                Stmt::AnnAssign(assign)
                    if is_runtest_hook_target(&assign.target)
                        || assign.value.as_deref().is_some_and(|value| {
                            builds_autouse_fixture(value) || is_alias_value(value)
                        }) =>
                {
                    self.has_conftest_reexport = true;
                }
                // `pytest.fixture(autouse=True)(fn)` as a bare statement still
                // registers `fn` on older pytest.
                Stmt::Expr(expr) if builds_autouse_fixture(&expr.value) => {
                    self.has_conftest_reexport = true;
                }
                Stmt::AugAssign(assign) if is_pytest_plugins_target(&assign.target) => {
                    self.has_plugins = true;
                }
                // Definitions under a module-level `if`, `try` or `with`.
                Stmt::If(if_stmt) => {
                    self.collect(&if_stmt.body, lifecycle);
                    self.collect(&if_stmt.orelse, lifecycle);
                }
                Stmt::Try(try_stmt) => self.collect_try(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    &try_stmt.orelse,
                    &try_stmt.finalbody,
                    lifecycle,
                ),
                Stmt::TryStar(try_stmt) => self.collect_try(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    &try_stmt.orelse,
                    &try_stmt.finalbody,
                    lifecycle,
                ),
                Stmt::With(with_stmt) => self.collect(&with_stmt.body, lifecycle),
                Stmt::AsyncWith(with_stmt) => self.collect(&with_stmt.body, lifecycle),
                // Definitions under a module-level loop or `match` (#6657).
                Stmt::For(for_stmt) => {
                    self.collect(&for_stmt.body, lifecycle);
                    self.collect(&for_stmt.orelse, lifecycle);
                }
                Stmt::AsyncFor(for_stmt) => {
                    self.collect(&for_stmt.body, lifecycle);
                    self.collect(&for_stmt.orelse, lifecycle);
                }
                Stmt::While(while_stmt) => {
                    self.collect(&while_stmt.body, lifecycle);
                    self.collect(&while_stmt.orelse, lifecycle);
                }
                Stmt::Match(match_stmt) => {
                    for case in &match_stmt.cases {
                        self.collect(&case.body, lifecycle);
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_try<'s>(
        &mut self,
        body: &'s [Stmt],
        handlers: &'s [ast::ExceptHandler],
        orelse: &'s [Stmt],
        finalbody: &'s [Stmt],
        lifecycle: &mut Vec<&'s [Stmt]>,
    ) {
        self.collect(body, lifecycle);
        for handler in handlers {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            self.collect(&handler.body, lifecycle);
        }
        self.collect(orelse, lifecycle);
        self.collect(finalbody, lifecycle);
    }

    fn note_function(&mut self, name: &str, decorators: &[Expr]) {
        if decorators.iter().any(is_autouse_fixture) {
            self.has_implicit_fixture = true;
        }
        if is_runtest_hook_name(name) {
            self.has_runtest_hook = true;
        }
        self.defined_names.insert(name.to_string());
    }
}

/// Whether a `conftest.py` can run assertion-like code around every test in
/// its scope without the test naming it (#6657): an `autouse` fixture (it may
/// assert in teardown), a `pytest_runtest_*` hook, or `pytest_plugins`.
pub(super) fn conftest_installs_implicit_setup(statements: &[Stmt]) -> bool {
    let mut context = PythonAdmissionContext::default();
    context.collect(statements, &mut Vec::new());
    context.has_implicit_fixture
        || context.has_runtest_hook
        || context.has_plugins
        || context.has_conftest_reexport
}

fn is_runtest_hook_name(name: &str) -> bool {
    name.starts_with("pytest_runtest")
        || matches!(
            name,
            "pytest_pyfunc_call"
                | "pytest_fixture_setup"
                | "pytest_fixture_post_finalizer"
                // Item-mutating hooks can attach marks or fixtures to tests.
                | "pytest_collection_modifyitems"
                | "pytest_itemcollected"
                | "pytest_pycollect_makeitem"
        )
}

/// Modules a conftest may import names from without re-exporting a fixture or
/// hook defined elsewhere. Any other `from X import name` (project or
/// third-party) may bring an autouse fixture or plugin hook into scope.
fn is_inert_import_module(module: &str) -> bool {
    let root = module.split('.').next().unwrap_or(module);
    matches!(
        root,
        "__future__"
            | "pytest"
            | "typing"
            | "typing_extensions"
            | "os"
            | "sys"
            | "pathlib"
            | "collections"
            | "dataclasses"
            | "json"
            | "re"
            | "functools"
            | "itertools"
            | "tempfile"
            | "shutil"
            | "contextlib"
            | "datetime"
    )
}

fn is_runtest_hook_target(target: &Expr) -> bool {
    match target {
        Expr::Name(name) => is_runtest_hook_name(name.id.as_str()),
        Expr::Tuple(tuple) => tuple.elts.iter().any(is_runtest_hook_target),
        Expr::List(list) => list.elts.iter().any(is_runtest_hook_target),
        _ => false,
    }
}

/// A bare name or attribute on the right-hand side
/// (`leak_check = fixtures_lib.leak_check`, `fx = pytest.fixture`): pytest
/// collects fixtures by module attribute, so the alias may register a fixture
/// or decorator defined elsewhere.
fn is_alias_value(value: &Expr) -> bool {
    matches!(value, Expr::Name(_) | Expr::Attribute(_))
}

/// A value that builds an autouse fixture decorator for later use:
/// `pytest.fixture(autouse=True)` or `functools.partial(pytest.fixture,
/// autouse=True)`.
fn builds_autouse_fixture(value: &Expr) -> bool {
    let Expr::Call(call) = value else {
        return false;
    };
    if is_autouse_fixture(value) {
        return true;
    }
    // `pytest.fixture(autouse=True)(fn)` applies the decorator immediately.
    if builds_autouse_fixture(call.func.as_ref()) {
        return true;
    }
    let is_partial =
        expr_full_name(call.func.as_ref()).is_some_and(|name| name.ends_with("partial"));
    is_partial
        && call
            .args
            .iter()
            .any(|arg| expr_full_name(arg).is_some_and(|name| name.ends_with("fixture")))
        && call
            .keywords
            .iter()
            .any(|keyword| keyword.arg.as_ref().is_none_or(|arg| arg == "autouse"))
}

fn is_pytest_plugins_target(target: &Expr) -> bool {
    matches!(target, Expr::Name(name) if name.id.as_str() == "pytest_plugins")
}

/// Every statement block nested directly inside a compound statement.
pub(super) fn nested_blocks(stmt: &Stmt) -> Vec<&[Stmt]> {
    match stmt {
        Stmt::FunctionDef(function) => vec![&function.body],
        Stmt::AsyncFunctionDef(function) => vec![&function.body],
        Stmt::ClassDef(class) => vec![&class.body],
        Stmt::If(if_stmt) => vec![&if_stmt.body, &if_stmt.orelse],
        Stmt::For(for_stmt) => vec![&for_stmt.body, &for_stmt.orelse],
        Stmt::AsyncFor(for_stmt) => vec![&for_stmt.body, &for_stmt.orelse],
        Stmt::While(while_stmt) => vec![&while_stmt.body, &while_stmt.orelse],
        Stmt::With(with_stmt) => vec![&with_stmt.body],
        Stmt::AsyncWith(with_stmt) => vec![&with_stmt.body],
        Stmt::Try(try_stmt) => try_blocks(
            &try_stmt.body,
            &try_stmt.handlers,
            &try_stmt.orelse,
            &try_stmt.finalbody,
        ),
        Stmt::TryStar(try_stmt) => try_blocks(
            &try_stmt.body,
            &try_stmt.handlers,
            &try_stmt.orelse,
            &try_stmt.finalbody,
        ),
        Stmt::Match(match_stmt) => match_stmt
            .cases
            .iter()
            .map(|case| case.body.as_slice())
            .collect(),
        _ => Vec::new(),
    }
}

fn try_blocks<'s>(
    body: &'s [Stmt],
    handlers: &'s [ast::ExceptHandler],
    orelse: &'s [Stmt],
    finalbody: &'s [Stmt],
) -> Vec<&'s [Stmt]> {
    let mut blocks = vec![body, orelse, finalbody];
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        blocks.push(&handler.body);
    }
    blocks
}

/// Names bound by `from . import x` / `from .m import y` at any depth.
fn relative_import_aliases(statements: &[Stmt], out: &mut BTreeSet<String>) {
    for stmt in statements {
        if let Stmt::ImportFrom(import) = stmt
            && import
                .level
                .as_ref()
                .is_some_and(|level| level.to_usize() > 0)
        {
            for alias in &import.names {
                out.insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
            }
        }
        for block in nested_blocks(stmt) {
            relative_import_aliases(block, out);
        }
    }
}

/// Module-level functions by name (every definition of a name), at any
/// module-level nesting.
fn module_function_defs<'s>(
    statements: &'s [Stmt],
    out: &mut BTreeMap<String, Vec<&'s ast::StmtFunctionDef>>,
) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => {
                out.entry(function.name.to_string())
                    .or_default()
                    .push(function);
            }
            Stmt::ClassDef(_) | Stmt::AsyncFunctionDef(_) => {}
            other => {
                for block in nested_blocks(other) {
                    module_function_defs(block, out);
                }
            }
        }
    }
}

/// Plain names that decorate a definition, directly or as the callee of a
/// decorator call (`@register`, `@register("k")`), at module or class level.
fn plain_decorator_names(statements: &[Stmt], out: &mut BTreeSet<String>) {
    for stmt in statements {
        let decorators: &[Expr] = match stmt {
            Stmt::FunctionDef(function) => &function.decorator_list,
            Stmt::AsyncFunctionDef(function) => &function.decorator_list,
            Stmt::ClassDef(class) => &class.decorator_list,
            _ => &[],
        };
        for decorator in decorators {
            let callee = match decorator {
                Expr::Call(call) => call.func.as_ref(),
                other => other,
            };
            if let Expr::Name(name) = callee {
                out.insert(name.id.to_string());
            }
        }
        if !matches!(stmt, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_)) {
            for block in nested_blocks(stmt) {
                plain_decorator_names(block, out);
            }
        }
    }
}

/// Global names a same-module decorator writes to when it runs
/// (`def register(f): HANDLERS.append(f); return f`), including through an
/// inner decorator factory. Its own parameters are not globals.
fn registering_roots(function: &ast::StmtFunctionDef, out: &mut Vec<String>) {
    let mut params = BTreeSet::new();
    parameter_names(&function.args, &mut params);
    registering_block_roots(&function.body, &params, out);
}

/// Roots written in `statements`, minus the parameters in scope at the write.
/// A nested function's parameters shadow only that function's own body.
fn registering_block_roots(statements: &[Stmt], params: &BTreeSet<String>, out: &mut Vec<String>) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => {
                let mut inner = params.clone();
                parameter_names(&function.args, &mut inner);
                registering_block_roots(&function.body, &inner, out);
            }
            Stmt::AsyncFunctionDef(function) => {
                let mut inner = params.clone();
                parameter_names(&function.args, &mut inner);
                registering_block_roots(&function.body, &inner, out);
            }
            other => {
                let mut roots = Vec::new();
                let mut bindings = Vec::new();
                module_bindings(std::slice::from_ref(other), &mut bindings, &mut roots);
                roots.extend(bindings.into_iter().flat_map(|(names, _)| names));
                out.extend(roots.into_iter().filter(|root| !params.contains(root)));
                // A nested def under `if`, `try`, `with` or a loop still runs.
                for block in nested_blocks(other) {
                    registering_block_roots(block, params, out);
                }
            }
        }
    }
}

fn parameter_names(args: &ast::Arguments, out: &mut BTreeSet<String>) {
    out.extend(
        args.posonlyargs
            .iter()
            .chain(args.args.iter())
            .chain(args.kwonlyargs.iter())
            .map(|arg| arg.def.arg.to_string()),
    );
    out.extend(args.vararg.iter().map(|arg| arg.arg.to_string()));
    out.extend(args.kwarg.iter().map(|arg| arg.arg.to_string()));
}

/// unittest classes a test class may inherit without inheriting hooks RIPR
/// cannot see. Only a spelling the module's imports resolve to these counts:
/// a project's own `TestCase` can carry an asserting `setUp`.
const SAFE_UNITTEST_BASES: &[&str] = &["TestCase", "IsolatedAsyncioTestCase"];

/// The base spellings that resolve, through this module's imports, to a
/// `SAFE_UNITTEST_BASES` class, plus `object`.
fn safe_base_spellings(imports: &[PythonImport]) -> BTreeSet<String> {
    let mut spellings = BTreeSet::from(["object".to_string()]);
    for import in imports {
        if import.source_module.is_empty() && import.imported == "unittest" {
            for base in SAFE_UNITTEST_BASES {
                spellings.insert(format!("{}.{base}", import.alias));
            }
        } else if import.source_module == "unittest"
            && SAFE_UNITTEST_BASES.contains(&import.imported.as_str())
        {
            spellings.insert(import.alias.clone());
        }
    }
    spellings
}

/// unittest, pytest xunit-style and nose setup/teardown hooks the runner
/// calls around a test without the test naming them.
const LIFECYCLE_HOOKS: &[&str] = &[
    "setUp",
    "tearDown",
    "setUpClass",
    "tearDownClass",
    "setUpModule",
    "tearDownModule",
    "asyncSetUp",
    "asyncTearDown",
    "setup",
    "teardown",
    "setup_method",
    "teardown_method",
    "setup_class",
    "teardown_class",
    "setup_function",
    "teardown_function",
    "setup_module",
    "teardown_module",
];

/// Module path segments that mark test-support code. A name imported from
/// such a module may be an assertion helper with any name.
fn is_test_support_path(path: &str) -> bool {
    path.split('.').any(|segment| {
        segment.starts_with("test")
            || segment.ends_with("_test")
            || segment.ends_with("_tests")
            || matches!(
                segment,
                "conftest" | "helpers" | "helper" | "fixtures" | "support" | "testing"
            )
    })
}

/// `request` members that bring in fixtures, marks or finalizers at run time.
const REQUEST_ESCAPES: &[&str] = &[
    "add_marker",
    "addfinalizer",
    "applymarker",
    "getfixturevalue",
    "getfuncargvalue",
];

/// A call on a built-in fixture that can assert or run arbitrary code:
/// `request` escapes, and any member of `recwarn` (`pop` raises
/// `AssertionError`) or `pytester`/`testdir` (`runpytest`, `assert_outcomes`).
fn builtin_member_is_assertion_like(root: &str, member: &str) -> bool {
    REQUEST_ESCAPES.contains(&member) || matches!(root, "recwarn" | "pytester" | "testdir")
}

/// Methods that wrap or replace unittest's own test execution; an override
/// can assert around `super().run(...)`.
const CLASS_LIFECYCLE_HOOKS: &[&str] = &[
    "__init__",
    "__init_subclass__",
    "doCleanups",
    "run",
    "debug",
    "__call__",
    "_callTestMethod",
    "_callSetUp",
    "_callTearDown",
    "_callCleanup",
    "_callAsync",
];

/// Modules whose context managers do not assert on exit. A `with` callee
/// imported from any other module (`responses.RequestsMock()`, `respx.mock`,
/// a project guard) may check on exit.
fn is_inert_with_module(qualified: &str) -> bool {
    let root = qualified.split('.').next().unwrap_or(qualified);
    matches!(
        root,
        "contextlib"
            | "tempfile"
            | "unittest"
            | "mock"
            | "os"
            | "pathlib"
            | "io"
            | "threading"
            | "decimal"
            | "warnings"
            | "sys"
            | "time"
            | "datetime"
            | "logging"
            | "socket"
            | "zipfile"
            | "tarfile"
            | "sqlite3"
            | "shutil"
            | "asyncio"
            | "concurrent"
            | "multiprocessing"
            | "typing"
    )
}

/// Third-party assertion, matcher and soft-check libraries (and the pytest
/// plugin namespace). Their entry points often carry no assertion-like name
/// (`nose.tools.eq_`, `pytest_check.check.equal`, `pytest_assume.assume`), so
/// a name imported from one is assertion-like by origin.
const ASSERTION_LIBRARY_ROOTS: &[&str] = &[
    "aioresponses",
    "assertpy",
    "doctest",
    "expects",
    "grappa",
    "hamcrest",
    "httpretty",
    "nose",
    "nose2",
    "pytest_assume",
    "pytest_check",
    "respx",
    "responses",
    "should_dsl",
    "softest",
    "sure",
    "testfixtures",
    "testtools",
    "twisted",
];

/// Whether a qualified import comes from an assertion library or a pytest
/// plugin module (`pytest_*`, other than `pytest_asyncio`).
fn is_assertion_library(qualified: &str) -> bool {
    let root = qualified.split('.').next().unwrap_or(qualified);
    ASSERTION_LIBRARY_ROOTS.contains(&root)
        || (root.starts_with("pytest_") && root != "pytest_asyncio")
}

/// Modules whose decorators wrap a test without asserting around it. Any other
/// imported decorator (`responses.activate`, `freeze_time`) can check on exit.
fn is_inert_decorator_module(qualified: &str) -> bool {
    let root = qualified.split('.').next().unwrap_or(qualified);
    matches!(
        root,
        "pytest"
            | "pytest_asyncio"
            | "functools"
            | "contextlib"
            | "hypothesis"
            | "unittest"
            | "typing"
            | "typing_extensions"
            | "dataclasses"
            | "abc"
            | "anyio"
            | "asyncio"
    )
}

/// Qualified callees that end or fail a test without an `assert`.
/// `warnings.simplefilter("error")` turns any later warning into a failure;
/// the filter action is not read, so every filter call counts.
const FAILING_CALLEES: &[&str] = &[
    "_thread.interrupt_main",
    "importlib.import_module",
    "os._exit",
    "os.abort",
    "os.kill",
    "os.killpg",
    "runpy.run_module",
    "runpy.run_path",
    "signal.raise_signal",
    "subprocess.run",
    "sys.exit",
    "unittest.main",
    "warnings.filterwarnings",
    "warnings.simplefilter",
];

/// The `pytest.` members that only build values or marks. Every other
/// `pytest.` call (`warns`, `deprecated_call`, `fail`, `exit`, ...) can fail
/// the test.
fn is_inert_pytest_member(qualified: &str) -> bool {
    matches!(qualified, "pytest.approx" | "pytest.param")
        || (qualified.starts_with("pytest.mark.")
            && !qualified.contains("usefixtures")
            && !qualified.contains("filterwarnings"))
}

/// Built-ins that compute values and cannot fail a test by themselves.
/// `exit`, `quit`, `eval`, `exec`, `compile`, `breakpoint` and `__import__`
/// are deliberately absent.
pub(in crate::analysis::language::python) const INERT_BUILTINS: &[&str] = &[
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "filter",
    "float",
    "format",
    "frozenset",
    "hasattr",
    "hash",
    "hex",
    "id",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "zip",
];

/// pytest's built-in fixtures. They supply inputs and capture state; they do
/// not assert on their own, so requesting one does not make admission
/// unresolved. Every other requested fixture might.
pub(super) const PYTEST_BUILTIN_FIXTURES: &[&str] = &[
    "cache",
    "capfd",
    "capfdbinary",
    "caplog",
    "capsys",
    "capsysbinary",
    "doctest_namespace",
    "monkeypatch",
    "pytestconfig",
    "pytester",
    "record_property",
    "record_testsuite_property",
    "record_xml_attribute",
    "recwarn",
    "request",
    "testdir",
    "tmp_path",
    "tmp_path_factory",
    "tmpdir",
    "tmpdir_factory",
];

/// Module-level assignments, including those under a module-level `if`,
/// `try` or `with`, as (bound names, value).
fn module_bindings<'s>(
    statements: &'s [Stmt],
    out: &mut Vec<(Vec<String>, &'s Expr)>,
    registries: &mut Vec<String>,
) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => registry_roots(&function.decorator_list, registries),
            Stmt::AsyncFunctionDef(function) => {
                registry_roots(&function.decorator_list, registries)
            }
            Stmt::ClassDef(class) => registry_roots(&class.decorator_list, registries),
            // A module-level method call on a global (`HANDLERS.append(f)`).
            Stmt::Expr(expr) => {
                if let Expr::Call(call) = expr.value.as_ref()
                    && let Expr::Attribute(attribute) = call.func.as_ref()
                {
                    let mut names = Vec::new();
                    binding_roots(&attribute.value, &mut names);
                    out.push((names, expr.value.as_ref()));
                }
            }
            Stmt::Assign(assign) => {
                let mut names = Vec::new();
                for target in &assign.targets {
                    binding_roots(target, &mut names);
                }
                out.push((names, assign.value.as_ref()));
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = assign.value.as_deref() {
                    let mut names = Vec::new();
                    binding_roots(&assign.target, &mut names);
                    out.push((names, value));
                }
            }
            Stmt::AugAssign(assign) => {
                let mut names = Vec::new();
                binding_roots(&assign.target, &mut names);
                out.push((names, assign.value.as_ref()));
            }
            Stmt::If(if_stmt) => {
                module_bindings(&if_stmt.body, out, registries);
                module_bindings(&if_stmt.orelse, out, registries);
            }
            Stmt::Try(try_stmt) => {
                for block in try_blocks(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    &try_stmt.orelse,
                    &try_stmt.finalbody,
                ) {
                    module_bindings(block, out, registries);
                }
            }
            Stmt::TryStar(try_stmt) => {
                for block in try_blocks(
                    &try_stmt.body,
                    &try_stmt.handlers,
                    &try_stmt.orelse,
                    &try_stmt.finalbody,
                ) {
                    module_bindings(block, out, registries);
                }
            }
            Stmt::With(with_stmt) => module_bindings(&with_stmt.body, out, registries),
            Stmt::AsyncWith(with_stmt) => module_bindings(&with_stmt.body, out, registries),
            // A registry filled in a module-level `while` or `match` (#6657).
            Stmt::While(while_stmt) => {
                module_bindings(&while_stmt.body, out, registries);
                module_bindings(&while_stmt.orelse, out, registries);
            }
            Stmt::Match(match_stmt) => {
                for case in &match_stmt.cases {
                    module_bindings(&case.body, out, registries);
                }
            }
            // `for f in (verify_a, verify_b): HANDLERS.append(f)`.
            Stmt::AsyncFor(for_stmt) => {
                let mut names = Vec::new();
                binding_roots(&for_stmt.target, &mut names);
                out.push((names, for_stmt.iter.as_ref()));
                module_bindings(&for_stmt.body, out, registries);
                module_bindings(&for_stmt.orelse, out, registries);
            }
            Stmt::For(for_stmt) => {
                let mut names = Vec::new();
                binding_roots(&for_stmt.target, &mut names);
                out.push((names, for_stmt.iter.as_ref()));
                module_bindings(&for_stmt.body, out, registries);
                module_bindings(&for_stmt.orelse, out, registries);
            }
            _ => {}
        }
    }
}

/// Root names of attribute decorators (`@HANDLERS.append`,
/// `@registry.register("k")`): the decorated definition is stored there.
fn registry_roots(decorators: &[Expr], out: &mut Vec<String>) {
    for decorator in decorators {
        let callee = match decorator {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        if let Expr::Attribute(attribute) = callee {
            binding_roots(&attribute.value, out);
        }
    }
}

/// Names bound by an assignment target; a subscript or attribute target
/// (`REGISTRY["k"] = f`) taints its root name.
fn binding_roots(target: &Expr, out: &mut Vec<String>) {
    match target {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| binding_roots(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| binding_roots(elt, out)),
        Expr::Starred(starred) => binding_roots(&starred.value, out),
        Expr::Subscript(subscript) => binding_roots(&subscript.value, out),
        Expr::Attribute(attribute) => binding_roots(&attribute.value, out),
        _ => {}
    }
}

/// A plain dotted name. Unlike `expr_full_name`, a call inside the chain
/// (`type(self)._check`) yields `None`: the call's result, not the callee's
/// name, decides what runs.
pub(super) fn dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => dotted_name(attribute.value.as_ref())
            .map(|prefix| format!("{prefix}.{}", attribute.attr)),
        _ => None,
    }
}

/// A dunder member (`self.__class__._check`, `sys.exit.__call__`) reaches
/// the object model, so the chain no longer names what runs.
fn has_dunder_member(segments: &[&str]) -> bool {
    segments
        .iter()
        .skip(1)
        .any(|segment| segment.starts_with("__"))
}

fn has_assertion_like_prefix(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    ASSERTION_LIKE_PREFIXES
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
}

/// Built-ins that can fail or end a test, or run code RIPR cannot read.
const UNSAFE_BUILTINS: &[&str] = &[
    "__import__",
    "breakpoint",
    "compile",
    "eval",
    "exec",
    "exit",
    "getattr",
    "globals",
    "locals",
    "quit",
    "vars",
];

/// Callee name prefixes that read as an assertion or a failure. They only
/// ever withhold `NoAssertionLike` (a method on a test-bound value such as
/// `result.verify()`), never grant it.
const ASSERTION_LIKE_PREFIXES: &[&str] = &[
    "assert", "check", "compare", "ensure", "expect", "fail", "must", "raise", "require", "should",
    "validate", "verify",
];

/// The parts of one test function the admission scan reads.
pub(super) struct PythonTestFunction<'a> {
    pub(super) body: &'a [Stmt],
    pub(super) decorators: &'a [Expr],
    /// The test's non-`self` parameters.
    pub(super) parameters: &'a [String],
    /// Module imports plus the test body's own imports.
    pub(super) imports: &'a [PythonImport],
    /// The enclosing test class path (`TestOuter.TestInner`), if any.
    pub(super) class_path: Option<&'a str>,
}

/// The admission state of one test.
///
/// `parametrize_argnames` are the names a statically certain
/// `@pytest.mark.parametrize` binds (`None` when the decorators cannot be
/// enumerated). A parameter that is neither a built-in fixture nor a known
/// parametrize argname is a fixture RIPR cannot see into.
pub(super) fn assertion_admission(
    test: &PythonTestFunction<'_>,
    assertions: &[PythonAssertion],
    parametrize_argnames: Option<&BTreeSet<String>>,
    context: &PythonAdmissionContext,
) -> PythonAssertionAdmission {
    if assertions
        .iter()
        .any(|assertion| assertion.oracle_shape != PythonOracleShape::UnknownCustomHelper)
    {
        return PythonAssertionAdmission::Recognized;
    }
    let opaque_class = test.class_path.is_some_and(|path| {
        path.split('.')
            .any(|class| context.opaque_classes.contains(class))
    });
    if !assertions.is_empty()
        || context.has_implicit_fixture
        || context.has_plugins
        || context.has_assertion_like_lifecycle
        || context.has_module_effect
        || opaque_class
    {
        return PythonAssertionAdmission::Unresolved;
    }
    // A built-in fixture name the module redefines (`def tmp_path(): ...`)
    // runs that fixture instead.
    let opaque_fixture = test.parameters.iter().any(|name| {
        (!PYTEST_BUILTIN_FIXTURES.contains(&name.as_str()) || context.defined_names.contains(name))
            && !parametrize_argnames.is_some_and(|argnames| argnames.contains(name))
    });
    if opaque_fixture {
        return PythonAssertionAdmission::Unresolved;
    }
    let scope = TestScope::of_body(
        &context.module_dir,
        test.parameters,
        test.body,
        parametrize_argnames,
    );
    let mut scan = BodyScan {
        context,
        imports: test.imports,
        scope: &scope,
        assertion_like: false,
    };
    // A decorator wraps the test: a same-module or unknown decorator may
    // assert around it, and `usefixtures` requests fixtures by name.
    for decorator in test.decorators {
        scan.decorator(decorator);
    }
    scan.statements(test.body);
    if scan.assertion_like {
        PythonAssertionAdmission::Unresolved
    } else {
        PythonAssertionAdmission::NoAssertionLike
    }
}

fn is_autouse_fixture(decorator: &Expr) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    // `fixture`, `pytest.fixture` and the old `pytest.yield_fixture`.
    let is_fixture =
        expr_full_name(call.func.as_ref()).is_some_and(|name| name.ends_with("fixture"));
    // A non-literal `autouse=` value cannot be ruled out, so it counts.
    is_fixture
        && call.keywords.iter().any(|keyword| {
            // `**options` may carry `autouse=True`.
            keyword.arg.is_none()
                || keyword.arg.as_ref().is_some_and(|arg| arg == "autouse")
                    && !matches!(
                        &keyword.value,
                        Expr::Constant(constant)
                            if matches!(constant.value, ast::Constant::Bool(false))
                    )
        })
}

fn applies_implicit_mark(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => applies_implicit_mark(&call.func),
        Expr::Attribute(attribute) => {
            matches!(attribute.attr.as_str(), "usefixtures" | "filterwarnings")
                || applies_implicit_mark(&attribute.value)
        }
        // A bare name may be an alias bound to any mark
        // (`mark = pytest.mark.usefixtures("db")`).
        Expr::Name(_) => true,
        Expr::List(list) => list.elts.iter().any(applies_implicit_mark),
        Expr::Tuple(tuple) => tuple.elts.iter().any(applies_implicit_mark),
        // Anything else may compute marks RIPR cannot read.
        _ => true,
    }
}

/// Names a test binds: its parameters, and every name its body assigns,
/// loops over, imports, catches or defines. A method on one of these values
/// is the test's own computation, not a hidden helper.
struct TestScope {
    /// The dotted directory of the test file (`e2e` for `e2e/test_m.py`).
    /// A module imported from there or below is test support.
    module_dir: String,
    builtin_fixtures: BTreeSet<String>,
    argnames: BTreeSet<String>,
    locals: BTreeSet<String>,
}

impl TestScope {
    fn of_body(
        module_dir: &str,
        parameters: &[String],
        body: &[Stmt],
        parametrize_argnames: Option<&BTreeSet<String>>,
    ) -> Self {
        let mut locals = BTreeSet::new();
        bound_names(body, &mut locals);
        Self {
            module_dir: module_dir.to_string(),
            builtin_fixtures: parameters
                .iter()
                .filter(|name| PYTEST_BUILTIN_FIXTURES.contains(&name.as_str()))
                .cloned()
                .collect(),
            argnames: parametrize_argnames.cloned().unwrap_or_default(),
            locals,
        }
    }
}

pub(super) fn bound_names(statements: &[Stmt], out: &mut BTreeSet<String>) {
    for stmt in statements {
        match stmt {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    target_names(target, out);
                }
            }
            Stmt::AnnAssign(assign) => target_names(&assign.target, out),
            Stmt::AugAssign(assign) => target_names(&assign.target, out),
            Stmt::For(for_stmt) => {
                target_names(&for_stmt.target, out);
                bound_names(&for_stmt.body, out);
                bound_names(&for_stmt.orelse, out);
            }
            Stmt::AsyncFor(for_stmt) => {
                target_names(&for_stmt.target, out);
                bound_names(&for_stmt.body, out);
                bound_names(&for_stmt.orelse, out);
            }
            Stmt::While(while_stmt) => {
                bound_names(&while_stmt.body, out);
                bound_names(&while_stmt.orelse, out);
            }
            Stmt::If(if_stmt) => {
                bound_names(&if_stmt.body, out);
                bound_names(&if_stmt.orelse, out);
            }
            Stmt::With(with_stmt) => {
                for item in &with_stmt.items {
                    if let Some(vars) = &item.optional_vars {
                        target_names(vars, out);
                    }
                }
                bound_names(&with_stmt.body, out);
            }
            Stmt::AsyncWith(with_stmt) => {
                for item in &with_stmt.items {
                    if let Some(vars) = &item.optional_vars {
                        target_names(vars, out);
                    }
                }
                bound_names(&with_stmt.body, out);
            }
            Stmt::Try(try_stmt) => {
                bound_names(&try_stmt.body, out);
                handler_names(&try_stmt.handlers, out);
                bound_names(&try_stmt.orelse, out);
                bound_names(&try_stmt.finalbody, out);
            }
            Stmt::TryStar(try_stmt) => {
                bound_names(&try_stmt.body, out);
                handler_names(&try_stmt.handlers, out);
                bound_names(&try_stmt.orelse, out);
                bound_names(&try_stmt.finalbody, out);
            }
            Stmt::Match(match_stmt) => {
                for case in &match_stmt.cases {
                    bound_names(&case.body, out);
                }
            }
            // A nested def or class is walked by the scan itself.
            Stmt::FunctionDef(function) => {
                out.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                out.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                out.insert(class.name.to_string());
            }
            _ => {}
        }
    }
}

fn handler_names(handlers: &[ast::ExceptHandler], out: &mut BTreeSet<String>) {
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        if let Some(name) = &handler.name {
            out.insert(name.to_string());
        }
        bound_names(&handler.body, out);
    }
}

fn target_names(target: &Expr, out: &mut BTreeSet<String>) {
    match target {
        Expr::Name(name) => {
            out.insert(name.id.to_string());
        }
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::Starred(starred) => target_names(&starred.value, out),
        _ => {}
    }
}

/// Walks every statement and expression of a test body, including nested
/// functions, lambdas, defaults and classes, looking for anything
/// assertion-like.
struct BodyScan<'a> {
    context: &'a PythonAdmissionContext,
    imports: &'a [PythonImport],
    scope: &'a TestScope,
    assertion_like: bool,
}

impl BodyScan<'_> {
    fn statements(&mut self, statements: &[Stmt]) {
        for stmt in statements {
            if self.assertion_like {
                return;
            }
            self.statement(stmt);
        }
    }

    fn statement(&mut self, stmt: &Stmt) {
        match stmt {
            // Any `assert` the oracle extractor did not record (one in a
            // nested function, for example) and any `raise` can fail the test.
            Stmt::Assert(_) | Stmt::Raise(_) => self.assertion_like = true,
            // Nested decorators, bases and metaclasses run when the
            // definition executes, so they are judged as calls.
            Stmt::FunctionDef(function) => {
                function
                    .decorator_list
                    .iter()
                    .for_each(|d| self.decorator(d));
                self.arguments(&function.args);
                self.statements(&function.body);
            }
            Stmt::AsyncFunctionDef(function) => {
                function
                    .decorator_list
                    .iter()
                    .for_each(|d| self.decorator(d));
                self.arguments(&function.args);
                self.statements(&function.body);
            }
            Stmt::ClassDef(class) => {
                class.bases.iter().for_each(|base| self.decorator(base));
                for keyword in &class.keywords {
                    self.decorator(&keyword.value);
                }
                class.decorator_list.iter().for_each(|d| self.decorator(d));
                self.statements(&class.body);
            }
            Stmt::Return(ret) => self.opt_expr(ret.value.as_deref()),
            Stmt::Delete(delete) => self.exprs(&delete.targets),
            Stmt::Assign(assign) => {
                self.exprs(&assign.targets);
                self.expr(&assign.value);
            }
            Stmt::TypeAlias(alias) => self.expr(&alias.value),
            Stmt::AugAssign(assign) => {
                self.expr(&assign.target);
                self.expr(&assign.value);
            }
            Stmt::AnnAssign(assign) => {
                self.expr(&assign.target);
                self.opt_expr(assign.value.as_deref());
            }
            Stmt::For(for_stmt) => {
                self.expr(&for_stmt.target);
                self.expr(&for_stmt.iter);
                self.statements(&for_stmt.body);
                self.statements(&for_stmt.orelse);
            }
            Stmt::AsyncFor(for_stmt) => {
                self.expr(&for_stmt.target);
                self.expr(&for_stmt.iter);
                self.statements(&for_stmt.body);
                self.statements(&for_stmt.orelse);
            }
            Stmt::While(while_stmt) => {
                self.expr(&while_stmt.test);
                self.statements(&while_stmt.body);
                self.statements(&while_stmt.orelse);
            }
            Stmt::If(if_stmt) => {
                self.expr(&if_stmt.test);
                self.statements(&if_stmt.body);
                self.statements(&if_stmt.orelse);
            }
            Stmt::With(with_stmt) => {
                self.with_items(&with_stmt.items);
                self.statements(&with_stmt.body);
            }
            Stmt::AsyncWith(with_stmt) => {
                self.with_items(&with_stmt.items);
                self.statements(&with_stmt.body);
            }
            Stmt::Match(match_stmt) => {
                self.expr(&match_stmt.subject);
                for case in &match_stmt.cases {
                    self.opt_expr(case.guard.as_deref());
                    self.statements(&case.body);
                }
            }
            Stmt::Try(try_stmt) => {
                self.statements(&try_stmt.body);
                self.handlers(&try_stmt.handlers);
                self.statements(&try_stmt.orelse);
                self.statements(&try_stmt.finalbody);
            }
            Stmt::TryStar(try_stmt) => {
                self.statements(&try_stmt.body);
                self.handlers(&try_stmt.handlers);
                self.statements(&try_stmt.orelse);
                self.statements(&try_stmt.finalbody);
            }
            Stmt::Expr(expr_stmt) => self.expr(&expr_stmt.value),
            Stmt::Import(_)
            | Stmt::ImportFrom(_)
            | Stmt::Global(_)
            | Stmt::Nonlocal(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }

    /// Default values run when a nested function or lambda is defined.
    fn arguments(&mut self, args: &ast::Arguments) {
        for arg in args
            .posonlyargs
            .iter()
            .chain(args.args.iter())
            .chain(args.kwonlyargs.iter())
        {
            self.opt_expr(arg.default.as_deref());
        }
    }

    fn decorator(&mut self, decorator: &Expr) {
        // An imported decorator wraps the test and may check around it.
        let head = match decorator {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        if let Some(name) = dotted_name(head)
            && let Some(qualified) = self.imported_name(&name)
            && !is_inert_decorator_module(&qualified)
        {
            self.assertion_like = true;
        }
        if let Expr::Call(_) = decorator {
            self.expr(decorator);
        } else if let Some(name) = dotted_name(decorator) {
            if self.name_is_assertion_like(&name) {
                self.assertion_like = true;
            }
        } else {
            self.assertion_like = true;
        }
    }

    fn with_items(&mut self, items: &[ast::WithItem]) {
        for item in items {
            let head = match &item.context_expr {
                Expr::Call(call) => call.func.as_ref(),
                other => other,
            };
            if let Some(name) = dotted_name(head)
                && let Some(qualified) = self.imported_name(&name)
                && !is_inert_with_module(&qualified)
                && !qualified.starts_with("pytest.")
            {
                self.assertion_like = true;
            }
            self.expr(&item.context_expr);
            self.opt_expr(item.optional_vars.as_deref());
        }
    }

    fn handlers(&mut self, handlers: &[ast::ExceptHandler]) {
        for handler in handlers {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            self.opt_expr(handler.type_.as_deref());
            self.statements(&handler.body);
        }
    }

    fn exprs(&mut self, exprs: &[Expr]) {
        for expr in exprs {
            self.expr(expr);
        }
    }

    fn opt_expr(&mut self, expr: Option<&Expr>) {
        if let Some(expr) = expr {
            self.expr(expr);
        }
    }

    fn comprehensions(&mut self, generators: &[ast::Comprehension]) {
        for generator in generators {
            self.expr(&generator.target);
            self.expr(&generator.iter);
            self.exprs(&generator.ifs);
        }
    }

    fn expr(&mut self, expr: &Expr) {
        if self.assertion_like {
            return;
        }
        match expr {
            Expr::Call(call) => {
                // `quiet(lambda: must_equal(got, want))` where `quiet`
                // swallows the helper's `AssertionError`: only the helper's
                // arguments can still assert.
                if let Some(inner) = self.swallowed_call(call) {
                    self.exprs(&inner.args);
                    for keyword in &inner.keywords {
                        self.expr(&keyword.value);
                    }
                    return;
                }
                if self.call_is_assertion_like(call) {
                    self.assertion_like = true;
                    return;
                }
                self.expr(&call.func);
                self.exprs(&call.args);
                for keyword in &call.keywords {
                    self.expr(&keyword.value);
                }
            }
            Expr::BoolOp(op) => self.exprs(&op.values),
            Expr::NamedExpr(named) => {
                self.expr(&named.target);
                self.expr(&named.value);
            }
            Expr::BinOp(op) => {
                self.expr(&op.left);
                self.expr(&op.right);
            }
            Expr::UnaryOp(op) => self.expr(&op.operand),
            Expr::Lambda(lambda) => {
                self.arguments(&lambda.args);
                self.expr(&lambda.body);
            }
            Expr::IfExp(if_exp) => {
                self.expr(&if_exp.test);
                self.expr(&if_exp.body);
                self.expr(&if_exp.orelse);
            }
            Expr::Dict(dict) => {
                for key in dict.keys.iter().flatten() {
                    self.expr(key);
                }
                self.exprs(&dict.values);
            }
            Expr::Set(set) => self.exprs(&set.elts),
            Expr::ListComp(comp) => {
                self.expr(&comp.elt);
                self.comprehensions(&comp.generators);
            }
            Expr::SetComp(comp) => {
                self.expr(&comp.elt);
                self.comprehensions(&comp.generators);
            }
            Expr::DictComp(comp) => {
                self.expr(&comp.key);
                self.expr(&comp.value);
                self.comprehensions(&comp.generators);
            }
            Expr::GeneratorExp(comp) => {
                self.expr(&comp.elt);
                self.comprehensions(&comp.generators);
            }
            Expr::Await(await_expr) => self.expr(&await_expr.value),
            Expr::Yield(yield_expr) => self.opt_expr(yield_expr.value.as_deref()),
            Expr::YieldFrom(yield_from) => self.expr(&yield_from.value),
            Expr::Compare(compare) => {
                self.expr(&compare.left);
                self.exprs(&compare.comparators);
            }
            Expr::FormattedValue(value) => {
                self.expr(&value.value);
                self.opt_expr(value.format_spec.as_deref());
            }
            Expr::JoinedStr(joined) => self.exprs(&joined.values),
            // `self._verify` passed as a callback (`self.addCleanup(...)`).
            Expr::Attribute(attribute) => {
                if matches!(attribute.value.as_ref(), Expr::Name(name) if matches!(name.id.as_str(), "self" | "cls"))
                    && self.context.defined_names.contains(attribute.attr.as_str())
                {
                    self.assertion_like = true;
                    return;
                }
                // An attribute of a call result (`import_module("sys").exit`)
                // can name any callable.
                if matches!(attribute.value.as_ref(), Expr::Call(_)) {
                    self.assertion_like = true;
                    return;
                }
                if let Some(name) = dotted_name(expr) {
                    if self.value_is_assertion_like(&name) {
                        self.assertion_like = true;
                        return;
                    }
                    // The whole dotted chain was judged as one name; its
                    // prefixes (`pytest.mark` in `pytest.mark.skip`) are not
                    // separate references.
                    if matches!(attribute.value.as_ref(), Expr::Name(_) | Expr::Attribute(_)) {
                        return;
                    }
                }
                self.expr(&attribute.value);
            }
            Expr::Subscript(subscript) => {
                self.expr(&subscript.value);
                self.expr(&subscript.slice);
            }
            Expr::Starred(starred) => self.expr(&starred.value),
            Expr::List(list) => self.exprs(&list.elts),
            Expr::Tuple(tuple) => self.exprs(&tuple.elts),
            Expr::Slice(slice) => {
                self.opt_expr(slice.lower.as_deref());
                self.opt_expr(slice.upper.as_deref());
                self.opt_expr(slice.step.as_deref());
            }
            // A same-module function or class passed or stored as a value
            // (`run = run_case`) may be called later.
            // A forbidden callee bound or passed as a value (`run = run_case`,
            // `map(run_case, xs)`, `stop = sys.exit`) may be called later.
            Expr::Name(name) => {
                if self.value_is_assertion_like(name.id.as_str()) {
                    self.assertion_like = true;
                }
            }
            Expr::Constant(_) => {}
        }
    }

    /// A call is assertion-like unless its callee resolves to something known
    /// not to assert. Calling the result of a call (`make_checker()(x)`) or a
    /// subscript (`checks[kind](x)`) is dynamic and so assertion-like.
    /// The helper call inside `wrapper(lambda: helper(...))` when `wrapper`
    /// is a swallowing wrapper and `helper` an assert-only def, both module
    /// defs the scope does not shadow or import.
    fn swallowed_call<'c>(&self, call: &'c ast::ExprCall) -> Option<&'c ast::ExprCall> {
        let module_def = |expr: &Expr, defs: &BTreeSet<String>| {
            matches!(expr, Expr::Name(name)
                if defs.contains(name.id.as_str())
                    && !self.scope.locals.contains(name.id.as_str())
                    && !self.scope.argnames.contains(name.id.as_str())
                    && self.imported_name(name.id.as_str()).is_none())
        };
        if !module_def(&call.func, &self.context.swallowers) || !call.keywords.is_empty() {
            return None;
        }
        let [Expr::Lambda(lambda)] = call.args.as_slice() else {
            return None;
        };
        let args = lambda.args.as_ref();
        if !args.posonlyargs.is_empty()
            || !args.args.is_empty()
            || !args.kwonlyargs.is_empty()
            || args.vararg.is_some()
            || args.kwarg.is_some()
        {
            return None;
        }
        let Expr::Call(inner) = lambda.body.as_ref() else {
            return None;
        };
        module_def(&inner.func, &self.context.assert_only).then_some(inner)
    }

    fn call_is_assertion_like(&self, call: &ast::ExprCall) -> bool {
        // `pytest.param(..., marks=pytest.mark.xfail(strict=True))` applies a
        // mark to one case: only `id=` is inert.
        if dotted_name(call.func.as_ref())
            .and_then(|name| self.imported_name(&name))
            .is_some_and(|qualified| qualified == "pytest.param")
            && call
                .keywords
                .iter()
                .any(|keyword| keyword.arg.as_ref().is_none_or(|arg| arg.as_str() != "id"))
        {
            return true;
        }
        if matches!(call.func.as_ref(), Expr::Call(_)) {
            return true;
        }
        match (dotted_name(call.func.as_ref()), call.func.as_ref()) {
            (Some(name), _) => self.name_is_assertion_like(&name),
            // A method on a computed value (`(tmp_path / "x").write_text(...)`,
            // `"a,b".split(",")`) acts on that value; the value itself is
            // walked separately. A method on a call or subscript result
            // (`type(self)._check(x)`, `import_module("sys").exit()`) can
            // reach any callable, so it stays assertion-like.
            (None, Expr::Attribute(attribute))
                if !matches!(attribute.value.as_ref(), Expr::Subscript(_) | Expr::Call(_)) =>
            {
                has_assertion_like_prefix(attribute.attr.as_str())
            }
            (None, _) => true,
        }
    }

    /// Whether a name used as a value, not called here, is something that
    /// could fail the test once called. Unlike a call, an unknown global used
    /// as a value (a module constant) is not suspect by itself.
    fn value_is_assertion_like(&self, name: &str) -> bool {
        let segments: Vec<&str> = name.split('.').collect();
        let root = segments.first().copied().unwrap_or(name);
        let last = segments.last().copied().unwrap_or(name);
        if has_dunder_member(&segments) {
            return true;
        }
        if matches!(root, "self" | "cls") {
            // The bare instance or class as a value (`t = self`,
            // `type(self)`) lets a local reach every method on it; an
            // inherited assertion method passed as a callback
            // (`d.addCallback(self.assertEqual, 5)`) is one by name.
            return segments.len() == 1 || has_assertion_like_prefix(last);
        }
        // A bare local holding a forbidden value is caught where it is
        // bound, so its own name (`expected = 10`) is not suspect. A member
        // of a local (`m.assert_called_once_with`, `v.validate`) still is.
        if self.scope.argnames.contains(root) || self.scope.locals.contains(root) {
            return segments.len() > 1 && has_assertion_like_prefix(last);
        }
        if has_assertion_like_prefix(last) {
            return true;
        }
        if self.scope.builtin_fixtures.contains(root) {
            return builtin_member_is_assertion_like(root, last);
        }
        if self.context.root_relative_aliases.contains(root) {
            // `from . import checks` in a root-level test file (#6657).
            return true;
        }
        if let Some(qualified) = self.imported_name(name) {
            return self.import_is_assertion_like(&qualified);
        }
        // A star import (`from tests.helpers import *`) can bind any
        // otherwise unknown global to a helper.
        let star_imported = self.imports.iter().any(|import| import.alias == "*")
            && !INERT_BUILTINS.contains(&root);
        self.context.defined_names.contains(root)
            || UNSAFE_BUILTINS.contains(&root)
            || star_imported
    }

    fn import_is_assertion_like(&self, qualified: &str) -> bool {
        is_test_support_path(qualified)
            || is_assertion_library(qualified)
            || (!self.scope.module_dir.is_empty()
                && qualified.starts_with(&format!("{}.", self.scope.module_dir)))
            || FAILING_CALLEES.contains(&qualified)
            || (qualified.starts_with("pytest.") && !is_inert_pytest_member(qualified))
    }

    fn name_is_assertion_like(&self, name: &str) -> bool {
        let segments: Vec<&str> = name.split('.').collect();
        let root = segments.first().copied().unwrap_or(name);
        let last = segments.last().copied().unwrap_or(name);
        if has_assertion_like_prefix(last) || has_dunder_member(&segments) {
            return true;
        }
        if matches!(root, "self" | "cls") {
            // `self.helper()` may be defined here or inherited; only
            // unittest's `subTest` is known not to assert. A method on an
            // attribute (`self.client.get()`) acts on a value the test or its
            // setup built, and setup hooks are scanned separately.
            return segments.len() == 2 && last != "subTest";
        }
        if self.scope.locals.contains(root) {
            return false;
        }
        if self.scope.builtin_fixtures.contains(root) {
            // `request.getfixturevalue("name")` pulls in any fixture and
            // `request.applymarker(...)` / `request.node.add_marker(...)`
            // attach marks (`xfail`, `usefixtures`) after collection.
            return builtin_member_is_assertion_like(root, last);
        }
        if self.scope.argnames.contains(root) {
            // Calling a parameter runs whatever the case supplies.
            return segments.len() == 1;
        }
        if self.context.root_relative_aliases.contains(root) {
            // `from . import checks` in a root-level test file (#6657).
            return true;
        }
        if let Some(qualified) = self.imported_name(name) {
            return self.import_is_assertion_like(&qualified);
        }
        if self.context.defined_names.contains(root) {
            return true;
        }
        if INERT_BUILTINS.contains(&root)
            || root.ends_with("Error")
            || root.ends_with("Exception")
            || root.ends_with("Warning")
        {
            return false;
        }
        // An unknown global: a module variable, a star import, `exit`,
        // `eval`, or a name bound somewhere RIPR does not track.
        true
    }

    /// The fully qualified spelling of a name whose root is imported:
    /// `from pytest import warns` makes `warns` read `pytest.warns`, and
    /// `import tests.helpers as h` makes `h.run` read `tests.helpers.run`.
    fn imported_name(&self, name: &str) -> Option<String> {
        self.imports
            .iter()
            .filter(|import| {
                name == import.alias || name.starts_with(&format!("{}.", import.alias))
            })
            .max_by_key(|import| import.alias.len())
            .map(|import| {
                let rest = &name[import.alias.len()..];
                if import.source_module.is_empty() {
                    format!("{}{rest}", import.imported)
                } else {
                    format!("{}.{}{rest}", import.source_module, import.imported)
                }
            })
    }
}

/// Set the helper half of `implicit_reach` per test (#19567). A module that
/// defines a function with an assertion-like name or an ordinary test-class
/// method ([`module_helper_heuristics`]) reaches only a test that can run
/// something the module defines: the file wires a helper up outside function
/// bodies (`helpers_wired`), or the test can name a local definition
/// ([`test_may_use_local_name`]). `source` and `statements` are one parse of
/// the file as written; the tests may come from the helper-inlined rewrite of
/// it, which keeps names and line numbers but no longer spells an inlined
/// helper's name.
pub(super) fn mark_helper_reach(
    source: &str,
    statements: &[Stmt],
    tests: &mut [super::PythonTest],
) {
    if !module_helper_heuristics(statements)
        || tests
            .iter()
            .all(|test| test.constant_rebinding.implicit_reach)
    {
        return;
    }
    let wired = module_helpers_wired(source, statements);
    let local = module_local_names(statements);
    let spans = function_spans(source, statements);
    for test in tests {
        if !test.constant_rebinding.implicit_reach {
            test.constant_rebinding.implicit_reach =
                wired || test_may_use_local_name(test, source, &spans, &local);
        }
    }
}

/// Every name this module binds outside import statements, at module scope,
/// in a class body or in a compound statement of either: functions, classes,
/// methods and assignment, loop and `with` targets. A test that spells none
/// of them cannot call a helper defined here, directly or through an alias.
/// Holds `*` when a binding cannot be enumerated (a `match` capture).
fn module_local_names(statements: &[Stmt]) -> BTreeSet<String> {
    fn targets(target: &Expr, names: &mut BTreeSet<String>) {
        match target {
            Expr::Name(name) => {
                names.insert(name.id.to_string());
            }
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| targets(elt, names)),
            Expr::List(list) => list.elts.iter().for_each(|elt| targets(elt, names)),
            Expr::Starred(starred) => targets(&starred.value, names),
            _ => {}
        }
    }
    fn walk(statements: &[Stmt], names: &mut BTreeSet<String>) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) => {
                    names.insert(function.name.to_string());
                }
                Stmt::AsyncFunctionDef(function) => {
                    names.insert(function.name.to_string());
                }
                Stmt::ClassDef(class) => {
                    names.insert(class.name.to_string());
                    walk(&class.body, names);
                }
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .for_each(|target| targets(target, names)),
                Stmt::AnnAssign(assign) => targets(&assign.target, names),
                Stmt::AugAssign(assign) => targets(&assign.target, names),
                Stmt::For(for_stmt) => {
                    targets(&for_stmt.target, names);
                    walk(&for_stmt.body, names);
                    walk(&for_stmt.orelse, names);
                }
                Stmt::AsyncFor(for_stmt) => {
                    targets(&for_stmt.target, names);
                    walk(&for_stmt.body, names);
                    walk(&for_stmt.orelse, names);
                }
                Stmt::While(while_stmt) => {
                    walk(&while_stmt.body, names);
                    walk(&while_stmt.orelse, names);
                }
                Stmt::If(if_stmt) => {
                    walk(&if_stmt.body, names);
                    walk(&if_stmt.orelse, names);
                }
                Stmt::With(with_stmt) => {
                    for item in &with_stmt.items {
                        if let Some(vars) = &item.optional_vars {
                            targets(vars, names);
                        }
                    }
                    walk(&with_stmt.body, names);
                }
                Stmt::AsyncWith(with_stmt) => {
                    for item in &with_stmt.items {
                        if let Some(vars) = &item.optional_vars {
                            targets(vars, names);
                        }
                    }
                    walk(&with_stmt.body, names);
                }
                Stmt::Try(try_stmt) => {
                    walk(&try_stmt.body, names);
                    for handler in &try_stmt.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        walk(&handler.body, names);
                    }
                    walk(&try_stmt.orelse, names);
                    walk(&try_stmt.finalbody, names);
                }
                Stmt::TryStar(try_stmt) => {
                    walk(&try_stmt.body, names);
                    for handler in &try_stmt.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        walk(&handler.body, names);
                    }
                    walk(&try_stmt.orelse, names);
                    walk(&try_stmt.finalbody, names);
                }
                Stmt::Match(match_stmt) => {
                    // Capture patterns bind names this walk does not read.
                    names.insert("*".to_string());
                    for case in &match_stmt.cases {
                        walk(&case.body, names);
                    }
                }
                _ => {}
            }
        }
    }
    let mut names = BTreeSet::new();
    walk(statements, &mut names);
    names
}

/// Names whose presence in a test means it can reach a definition without
/// spelling it: a namespace or attribute lookup by string.
pub(super) const DYNAMIC_LOOKUPS: &[&str] = &[
    "__bases__",
    "__code__",
    "__dict__",
    "__getattribute__",
    "__globals__",
    "__import__",
    "__mro__",
    "__subclasses__",
    "_getframe",
    "attrgetter",
    "currentframe",
    "dir",
    "eval",
    "exec",
    "f_globals",
    "f_locals",
    "get_objects",
    "get_referrers",
    "getattr",
    "getmembers",
    "getmodule",
    "globals",
    "import_module",
    "importorskip",
    "locals",
    "methodcaller",
    "modules",
    "reload",
    "stack",
    "vars",
];

/// Whether `test` can run something its own file defines: it carries a
/// decorator other than `pytest.mark.parametrize`, takes a parameter (a
/// fixture or a row value, either of which may be a local definition), or its
/// source text from `def` on, strings included, spells a local name other
/// than its own or a dynamic lookup. Fails closed: a spelled name counts
/// whatever its role, and a test whose source text is not found, or holds a
/// non-ASCII character (Python folds identifiers to NFKC, so `ｃheck` names
/// `check`), counts as using one. The text is read from the file as written.
fn test_may_use_local_name(
    test: &super::PythonTest,
    source: &str,
    functions: &[FunctionSpan],
    local: &BTreeSet<String>,
) -> bool {
    if local.contains("*")
        || !test.fixtures.is_empty()
        || test
            .decorators
            .iter()
            .any(|decorator| decorator != "pytest.mark.parametrize")
    {
        return true;
    }
    let Some(text) = functions
        .iter()
        .find(|span| span.name == test.name && span.lines.contains(&test.line))
        .and_then(|span| source.get(span.bytes.clone()))
    else {
        return true;
    };
    if !text.is_ascii() {
        return true;
    }
    let is_word = |c: char| c == '_' || crate::analysis::is_name_letter(c);
    text.split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty() && *word != test.name)
        .any(|word| {
            if test
                .constant_rebinding
                .module_approx_bands
                .iter()
                .any(|constant| constant.name == word)
                || test.value_helpers.iter().any(|helper| {
                    helper.name == word
                        && super::approx_behind_name::value_helper_returns_explicit_approx_band(
                            helper, test,
                        )
                })
            {
                return false;
            }
            local.contains(word) || DYNAMIC_LOOKUPS.contains(&word) || mangled_local(word, local)
        })
}

/// Whether `word` is the spelling Python gives a class-private name of this
/// module from outside its class (`_TestShop__probe` for `__probe`): a
/// leading underscore, then some suffix that starts with two underscores and
/// is a local name. The class part is not checked, so this only over-matches.
fn mangled_local(word: &str, local: &BTreeSet<String>) -> bool {
    // Every offset is tried: a class name may itself end in an underscore
    // (`_TestShop___probe` for `__probe` of `TestShop_`).
    word.starts_with('_')
        && (1..word.len()).any(|at| {
            word.get(at..)
                .is_some_and(|tail| tail.starts_with("__") && local.contains(tail))
        })
}

/// Where one function sits in its file: its byte range from `def` (or
/// `async`) on, and the 1-based lines that range covers.
struct FunctionSpan {
    name: String,
    bytes: std::ops::Range<usize>,
    lines: std::ops::RangeInclusive<usize>,
}

/// Every function at module scope or in a class at any depth, in one pass.
fn function_spans(source: &str, statements: &[Stmt]) -> Vec<FunctionSpan> {
    fn walk(statements: &[Stmt], line_starts: &[usize], spans: &mut Vec<FunctionSpan>) {
        for statement in statements {
            let (name, range) = match statement {
                Stmt::FunctionDef(function) => (&function.name, function.range),
                Stmt::AsyncFunctionDef(function) => (&function.name, function.range),
                Stmt::ClassDef(class) => {
                    walk(&class.body, line_starts, spans);
                    continue;
                }
                _ => continue,
            };
            let bytes = usize::from(range.start())..usize::from(range.end());
            let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
            spans.push(FunctionSpan {
                name: name.to_string(),
                lines: line_of(bytes.start)..=line_of(bytes.end),
                bytes,
            });
        }
    }
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let mut spans = Vec::new();
    walk(statements, &line_starts, &mut spans);
    spans
}

/// The two helper heuristics the broad `implicit_reach` fact adds to
/// [`module_setup_reach`]: a function with an assertion-like name and an
/// ordinary method of a test class. `implicit_reach` is whether code outside
/// any test function can run at the owner implicitly in this module, from
/// evidence RIPR can see (#5491 `missing_input`), decided by existence so the
/// row pass fails closed without reading what that code calls; autouse
/// fixtures imported by name, import side effects, plugins from ini/addopts
/// and `sitecustomize` stay invisible.
fn module_helper_heuristics(statements: &[Stmt]) -> bool {
    defines_assertion_like_helper(statements) || has_non_test_class_method(statements)
}

/// The same, without the functions and methods named in `read`: helpers whose
/// calls the tests now hold as statements.
pub(super) fn module_helpers_but(statements: &[Stmt], read: &BTreeSet<String>) -> bool {
    let stays = |statement: &Stmt| !matches!(statement, Stmt::FunctionDef(function) if read.contains(function.name.as_str()));
    let mut left = statements.to_vec();
    left.retain(stays);
    for statement in &mut left {
        if let Stmt::ClassDef(class) = statement {
            class.body.retain(stays);
        }
    }
    module_helper_heuristics(&left)
}

/// The narrower half of the broad `implicit_reach` fact (#19567): code in this
/// module that the runner executes around a test without the test body naming
/// it. Everything `implicit_reach` counts except its two helper
/// heuristics, a function with an assertion-like name and an ordinary method
/// of a test class: those run only when a test calls them, so a rule that
/// asks "can setup change this value before the test's own lines run" reads
/// this fact, while a rule that reads the test body as every call into the
/// owner keeps the broad one. A class method the runner itself may call stays
/// counted: a dunder, or an override of a `unittest.TestCase` member on a
/// class that has a base.
pub(super) fn module_setup_reach(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> bool {
    let mut context = PythonAdmissionContext {
        safe_bases: safe_base_spellings(imports),
        ..PythonAdmissionContext::default()
    };
    let mut lifecycle = Vec::new();
    context.collect(statements, &mut lifecycle);
    context.has_implicit_fixture
        || context.has_plugins
        || context.has_runtest_hook
        || !context.opaque_classes.is_empty()
        || !lifecycle.is_empty()
        // A star import can bring an autouse fixture or hook into the module.
        || imports
            .iter()
            .any(|import| import.alias == "*" || import.imported == "*")
        || has_runner_called_method(statements)
        || statements.iter().any(|statement| match statement {
            // A `pytest_*` function in a test module is a live hook, like conftest's.
            // `load_tests` is the unittest loader protocol, run before any
            // test of the module (#19567 review).
            Stmt::FunctionDef(function) => {
                function.name.as_str().starts_with("pytest_") || function.name.as_str() == "load_tests"
            }
            Stmt::AsyncFunctionDef(function) => function.name.as_str().starts_with("pytest_"),
            _ => false,
        })
        || module_level_effects(source, statements)
}

/// Whether module-import-time code can reach the owner through a `def` or
/// `class` header or a conditional import (#10040 `no_call_path`): the header
/// runs when the module loads, so a decorator (`@score`, `@m.score`,
/// `@g(1)`), a default or annotation holding a call, or a class base or
/// keyword holding a call is a call path the test body never shows. Any
/// decorator outside a short inert list, any `(` in a parameter list, return
/// annotation, class base or keyword, and any module-level compound statement
/// (`try`, `if`, `with`, `for`, `while`, `match`) that holds an import or a
/// call, is an effect. Nested class bodies are walked like the module.
/// Subscripted annotations (`Foo[int]`) and attribute reads stay invisible
/// limits.
pub(super) fn module_header_effects(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> bool {
    let names = bound_import_names(imports);
    header_effects(source, statements, &names)
}

/// The local names the module's imports bind, except `pytest` and `unittest`
/// (whose APIs the closed-body readings vouch for) and the `*` of a star
/// import (withheld elsewhere).
pub(super) fn bound_import_names(imports: &[PythonImport]) -> Vec<String> {
    imports
        .iter()
        .map(|import| {
            // `import a.b.c` binds only `a`; its alias field holds the full
            // dotted spelling. `import a.b as x` and `from m import y`
            // bind their alias.
            if import.source_module.is_empty()
                && (import.alias.is_empty() || import.alias == import.imported)
            {
                import.imported.split('.').next().unwrap_or("").to_string()
            } else {
                import.alias.clone()
            }
        })
        .filter(|name| !matches!(name.as_str(), "" | "*" | "pytest" | "unittest"))
        .collect()
}

/// Whether `text` mentions `word` as a whole identifier.
pub(super) fn mentions_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c == '_' || crate::analysis::is_name_letter(c);
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(word) {
        let start = from + rel;
        let end = start + word.len();
        if !text[..start].chars().next_back().is_some_and(is_word)
            && !text[end..].chars().next().is_some_and(is_word)
        {
            return true;
        }
        from = end;
    }
    false
}

/// A decorator spelled as one dotted name with at most one flat argument
/// group, `name` or `name(args)` with no nested parenthesis.
fn is_flat_decorator(spelled: &str) -> bool {
    let (head, rest) = match spelled.find('(') {
        Some(at) => (&spelled[..at], Some(&spelled[at..])),
        None => (spelled, None),
    };
    let name_ok = head
        .chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_alphabetic())
        && head
            .chars()
            .all(|c| c == '_' || c == '.' || crate::analysis::is_name_letter(c));
    name_ok
        && rest.is_none_or(|group| {
            group.ends_with(')') && !group[1..group.len() - 1].contains(['(', ')'])
        })
}

fn is_standalone_string_literal(statement: &Stmt) -> bool {
    matches!(
        statement,
        Stmt::Expr(expr) if matches!(
            expr.value.as_ref(),
            Expr::Constant(node) if matches!(node.value, ast::Constant::Str(_))
        )
    )
}

fn header_effects(source: &str, statements: &[Stmt], names: &[String]) -> bool {
    use rustpython_parser::text_size::TextRange;
    let text = |range: TextRange| -> &str {
        source
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or("(")
    };
    let mentions_import = |text: &str| names.iter().any(|name| mentions_word(text, name));
    let bad_decorator = |decorator: &Expr| {
        let spelled = text(decorator.range());
        let head = spelled.split('(').next().unwrap_or(spelled);
        let inert = head.starts_with("pytest.mark.")
            || head == "pytest.fixture"
            || matches!(
                head,
                "staticmethod"
                    | "classmethod"
                    | "unittest.skip"
                    | "unittest.skipIf"
                    | "unittest.skipUnless"
                    | "unittest.expectedFailure"
            );
        !is_flat_decorator(spelled) || !inert || mentions_import(spelled)
    };
    let has_call = |range: TextRange| {
        let spelled = text(range);
        spelled.contains('(') || mentions_import(spelled)
    };
    fn arguments_hold_call(
        args: &ast::Arguments,
        has_call: &dyn Fn(rustpython_parser::text_size::TextRange) -> bool,
    ) -> bool {
        let annotated = |arg: &ast::Arg| {
            arg.annotation
                .as_ref()
                .is_some_and(|annotation| has_call(annotation.range()))
        };
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .any(|param| {
                annotated(&param.def)
                    || param
                        .default
                        .as_ref()
                        .is_some_and(|default| has_call(default.range()))
            })
            || args.vararg.as_deref().is_some_and(annotated)
            || args.kwarg.as_deref().is_some_and(annotated)
    }
    statements.iter().any(|statement| match statement {
        Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::Pass(_) => false,
        statement if is_standalone_string_literal(statement) => false,
        Stmt::FunctionDef(function) => {
            function.decorator_list.iter().any(bad_decorator)
                || arguments_hold_call(&function.args, &has_call)
                || function
                    .returns
                    .as_ref()
                    .is_some_and(|r| has_call(r.range()))
        }
        Stmt::AsyncFunctionDef(function) => {
            function.decorator_list.iter().any(bad_decorator)
                || arguments_hold_call(&function.args, &has_call)
                || function
                    .returns
                    .as_ref()
                    .is_some_and(|r| has_call(r.range()))
        }
        Stmt::ClassDef(class) => {
            class.decorator_list.iter().any(bad_decorator)
                || class.bases.iter().any(|base| has_call(base.range()))
                || class
                    .keywords
                    .iter()
                    .any(|keyword| has_call(keyword.range()))
                || header_effects(source, &class.body, names)
        }
        // Everything else runs at import: a call, an import, or any use of an
        // imported object (`X = OBJ.attr`, `assert OBJ == 1`, `with CTX:`,
        // `for i in ITEMS:`, `if OBJ:`) can run code through dunders and
        // properties. A `(` anywhere in the statement (`if (True):` too) is
        // an accepted recall cost; the shared `module_level_effects` check
        // enforces it as well and this repeats it as defense in depth.
        other => {
            let body = text(other.range());
            body.contains('(') || mentions_word(body, "import") || mentions_import(body)
        }
    })
}

/// A function defined in the module whose name suggests an assertion helper
/// (`assert_*`, `check_*`, `verify_*`): a test calling it through `self` hides
/// the owner call inside it.
fn defines_assertion_like_helper(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::FunctionDef(function) => is_assertion_like_name(function.name.as_str()),
        Stmt::AsyncFunctionDef(function) => is_assertion_like_name(function.name.as_str()),
        Stmt::ClassDef(class) => defines_assertion_like_helper(&class.body),
        _ => false,
    })
}

fn is_assertion_like_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["assert", "check", "verify"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// A method of a class in the module whose name does not start with `test`: a
/// helper the tests may call through `self` (hooks and fixtures are handled
/// separately).
fn has_non_test_class_method(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::ClassDef(class) => class.body.iter().any(|member| match member {
            Stmt::FunctionDef(function) => !function.name.as_str().starts_with("test"),
            Stmt::AsyncFunctionDef(function) => !function.name.as_str().starts_with("test"),
            Stmt::ClassDef(_) => has_non_test_class_method(std::slice::from_ref(member)),
            _ => false,
        }),
        _ => false,
    })
}

/// A method the test runner or the object protocol may call without the test
/// naming it: a dunder (`__getattr__`, `__eq__`, a module `__getattr__`), or,
/// on a class with a base, a method that overrides a `unittest.TestCase`
/// member (`run`, `id`, `_callTestMethod`, an `assert*` another assert method
/// calls), or a `pytest_*` hook defined on a test class. Setup and teardown
/// hooks are collected separately.
fn has_runner_called_method(statements: &[Stmt]) -> bool {
    let is_dunder = |name: &str| name.len() > 4 && name.starts_with("__") && name.ends_with("__");
    // A `pytest_*` method on a test class is a hook pytest calls at
    // collection (`pytest_generate_tests`), before any test runs.
    let runner_called = |name: &str, has_base: bool| {
        is_dunder(name)
            || name.starts_with("pytest_")
            || (has_base && UNITTEST_MEMBERS.contains(&name))
    };
    statements.iter().any(|statement| match statement {
        Stmt::FunctionDef(function) => is_dunder(function.name.as_str()),
        Stmt::AsyncFunctionDef(function) => is_dunder(function.name.as_str()),
        Stmt::ClassDef(class) => {
            let has_base = !class.bases.is_empty();
            class.body.iter().any(|member| {
                match member {
                Stmt::FunctionDef(function) => runner_called(function.name.as_str(), has_base),
                Stmt::AsyncFunctionDef(function) => runner_called(function.name.as_str(), has_base),
                // `pytest_generate_tests = staticmethod(_gen)` or a lambda is
                // the same hook.
                Stmt::Assign(assign) => assign.targets.iter().any(|target| {
                    matches!(target, Expr::Name(name) if name.id.as_str().starts_with("pytest_"))
                }),
                Stmt::AnnAssign(assign) => matches!(
                    assign.target.as_ref(),
                    Expr::Name(name) if name.id.as_str().starts_with("pytest_")
                ),
                Stmt::ClassDef(_) => has_runner_called_method(std::slice::from_ref(member)),
                _ => false,
            }
            })
        }
        _ => false,
    })
}

/// Names a test module binds outside its test functions to code a test can
/// run (#19567 review): `def` and `class` names at module level and in class
/// bodies (nested classes included), module- or class-level assignment
/// targets whose value is not a plain literal (a constant or a container of
/// constants), and `for` targets, read into
/// compound blocks (`if`, `try`, `with`, loops, `match`) too. A `test*` function is a test,
/// not a helper, and is left out. Sorted and unique.
/// Bare names each module-level helper `def` may call in its body. Used when
/// a truncating `pytest.raises` body reaches the owner only through such a
/// helper (#17580 review, #22171).
pub(super) fn module_helper_callees(
    statements: &[Stmt],
) -> std::collections::HashMap<String, Vec<String>> {
    use super::exception_body_live::live_body_prefix;
    use super::module_constants::visit_exprs_in_statements;
    use std::collections::{BTreeSet, HashMap};
    let helpers: BTreeSet<String> = module_helper_names(statements).into_iter().collect();
    let mut callees_of = |body: &[Stmt]| {
        let mut callees = BTreeSet::new();
        visit_exprs_in_statements(live_body_prefix(body), &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            match call.func.as_ref() {
                Expr::Name(name) => {
                    callees.insert(name.id.to_string());
                }
                Expr::Attribute(attribute) => {
                    callees.insert(attribute.attr.to_string());
                }
                _ => {}
            }
        });
        callees.into_iter().collect::<Vec<_>>()
    };
    let mut out = HashMap::new();
    fn walk(
        statements: &[Stmt],
        helpers: &BTreeSet<String>,
        callees_of: &mut impl FnMut(&[Stmt]) -> Vec<String>,
        out: &mut HashMap<String, Vec<String>>,
    ) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) if helpers.contains(function.name.as_str()) => {
                    out.insert(function.name.to_string(), callees_of(&function.body));
                }
                Stmt::ClassDef(class) => {
                    for stmt in &class.body {
                        match stmt {
                            Stmt::FunctionDef(function)
                                if !function.name.as_str().starts_with("test") =>
                            {
                                out.insert(
                                    format!("self.{}", function.name),
                                    callees_of(&function.body),
                                );
                            }
                            _ => {}
                        }
                    }
                    walk(&class.body, helpers, callees_of, out);
                }
                _ => {}
            }
        }
    }
    walk(statements, &helpers, &mut callees_of, &mut out);
    out
}

pub(super) fn module_helper_names(statements: &[Stmt]) -> Vec<String> {
    // A constant, or a container whose elements are all constants
    // (`CASES = [("gold", 10)]`), cannot hold a callable.
    fn plain_literal(value: &Expr) -> bool {
        match value {
            Expr::Constant(_) => true,
            Expr::UnaryOp(unary) => matches!(unary.operand.as_ref(), Expr::Constant(_)),
            Expr::Tuple(tuple) => tuple.elts.iter().all(plain_literal),
            Expr::List(list) => list.elts.iter().all(plain_literal),
            Expr::Set(set) => set.elts.iter().all(plain_literal),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .all(|key| key.as_ref().is_some_and(plain_literal))
                    && dict.values.iter().all(plain_literal)
            }
            _ => false,
        }
    }
    fn walk(statements: &[Stmt], out: &mut BTreeSet<String>) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) if !function.name.as_str().starts_with("test") => {
                    out.insert(function.name.to_string());
                }
                Stmt::AsyncFunctionDef(function) if !function.name.as_str().starts_with("test") => {
                    out.insert(function.name.to_string());
                }
                Stmt::ClassDef(class) => {
                    out.insert(class.name.to_string());
                    walk(&class.body, out);
                }
                Stmt::Assign(assign) if !plain_literal(&assign.value) => {
                    assign
                        .targets
                        .iter()
                        .for_each(|target| target_names(target, out));
                }
                Stmt::AnnAssign(assign)
                    if assign
                        .value
                        .as_deref()
                        .is_some_and(|value| !plain_literal(value)) =>
                {
                    target_names(&assign.target, out);
                }
                // A loop variable can hold a helper (`for HOOK in [_wipe]`).
                Stmt::For(for_stmt) => {
                    target_names(&for_stmt.target, out);
                    for block in nested_blocks(statement) {
                        walk(block, out);
                    }
                }
                Stmt::AsyncFor(for_stmt) => {
                    target_names(&for_stmt.target, out);
                    for block in nested_blocks(statement) {
                        walk(block, out);
                    }
                }
                // Names bound inside `if`, `try`, `with`, `while` and `match`
                // blocks at module or class level are bound all the same.
                Stmt::If(_)
                | Stmt::Try(_)
                | Stmt::TryStar(_)
                | Stmt::With(_)
                | Stmt::AsyncWith(_)
                | Stmt::While(_)
                | Stmt::Match(_) => {
                    for block in nested_blocks(statement) {
                        walk(block, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(statements, &mut out);
    out.into_iter().collect()
}

/// Whether a function the test module defines outside its tests is named
/// anywhere outside function bodies (#19567 review): bound to a hook name
/// (`pytest_generate_tests = check_gen`), passed in a decorator
/// (`ids=check_ids`, a parametrize row), kept in a module list or class
/// attribute. Such a helper can run without a test body naming it. An
/// unreadable file counts as wired.
pub(super) fn module_helpers_wired(source: &str, statements: &[Stmt]) -> bool {
    fn defs(statements: &[Stmt], out: &mut BTreeSet<String>) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) if !function.name.as_str().starts_with("test") => {
                    out.insert(function.name.to_string());
                }
                Stmt::AsyncFunctionDef(function) if !function.name.as_str().starts_with("test") => {
                    out.insert(function.name.to_string());
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) => {}
                _ => {
                    for block in nested_blocks(statement) {
                        defs(block, out);
                    }
                }
            }
        }
    }
    let mut helpers = BTreeSet::new();
    defs(statements, &mut helpers);
    if helpers.is_empty() {
        return false;
    }
    super::constant_arithmetic::names_outside(source, statements, |_| true)
        .is_none_or(|names| names.iter().any(|name| helpers.contains(name)))
}

/// Non-dunder members of `unittest.TestCase` and `IsolatedAsyncioTestCase`
/// that a subclass method can override, setup and teardown hooks aside,
/// including the runner internals of Python 3.8 to 3.10.
pub(super) const UNITTEST_MEMBERS: &[&str] = &[
    "_addDuration",
    "_addExpectedFailure",
    "_addSkip",
    "_addUnexpectedSuccess",
    "_assertNotWarns",
    "_asyncioLoopRunner",
    "_baseAssertEqual",
    "_callAsync",
    "_callCleanup",
    "_callMaybeAsync",
    "_callSetUp",
    "_callTearDown",
    "_callTestMethod",
    "_executeTestPart",
    "_feedErrorsToResult",
    "_formatMessage",
    "_getAssertEqualityFunc",
    "_setupAsyncioLoop",
    "_setupAsyncioRunner",
    "_tearDownAsyncioLoop",
    "_tearDownAsyncioRunner",
    "_truncateMessage",
    "addAsyncCleanup",
    "addClassCleanup",
    "addCleanup",
    "addTypeEqualityFunc",
    "assertAlmostEqual",
    "assertCountEqual",
    "assertDictEqual",
    "assertEqual",
    "assertFalse",
    "assertGreater",
    "assertGreaterEqual",
    "assertIn",
    "assertIs",
    "assertIsInstance",
    "assertIsNone",
    "assertIsNot",
    "assertIsNotNone",
    "assertLess",
    "assertLessEqual",
    "assertListEqual",
    "assertLogs",
    "assertMultiLineEqual",
    "assertNoLogs",
    "assertNotAlmostEqual",
    "assertNotEqual",
    "assertNotIn",
    "assertNotIsInstance",
    "assertNotRegex",
    "assertRaises",
    "assertRaisesRegex",
    "assertRegex",
    "assertSequenceEqual",
    "assertSetEqual",
    "assertTrue",
    "assertTupleEqual",
    "assertWarns",
    "assertWarnsRegex",
    "countTestCases",
    "debug",
    "defaultTestResult",
    "doClassCleanups",
    "doCleanups",
    "enterAsyncContext",
    "enterClassContext",
    "enterContext",
    "fail",
    "id",
    "run",
    "shortDescription",
    "skipTest",
    "subTest",
];

/// A module-level statement that can run code or rewrite another module at
/// import: any `pytestmark`, a statement whose source holds a call, or an
/// attribute or subscript assignment (`s.can_reserve = fake`). Imports,
/// definitions, docstrings and plain constants do not count.
pub(super) fn module_level_effects(source: &str, statements: &[Stmt]) -> bool {
    let writes_through = |target: &Expr| matches!(target, Expr::Attribute(_) | Expr::Subscript(_));
    statements.iter().any(|statement| match statement {
        Stmt::FunctionDef(_)
        | Stmt::AsyncFunctionDef(_)
        | Stmt::ClassDef(_)
        | Stmt::Import(_)
        | Stmt::ImportFrom(_)
        | Stmt::Pass(_) => false,
        Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => false,
        Stmt::Assign(assign)
            if assign.targets.iter().any(|target| {
                writes_through(target)
                    || matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark")
            }) =>
        {
            true
        }
        Stmt::AugAssign(assign) if writes_through(&assign.target) => true,
        Stmt::AnnAssign(assign) if writes_through(&assign.target) => true,
        other => {
            let range = other.range();
            source
                .get(usize::from(range.start())..usize::from(range.end()))
                .is_none_or(|text| text.contains('('))
        }
    })
}
