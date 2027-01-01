//! pytest fixture definitions and test-to-fixture resolution (#4563).
//!
//! A test that receives the owner's result through a fixture parameter does
//! not call the owner in its own body. This module records module-level
//! `@pytest.fixture` functions per file and attaches, to each test, the
//! definitions its parameters name: the test's own module first, then
//! `conftest.py` files up the directory chain (nearest wins, as pytest
//! resolves them). Facts are advisory: a fixture that cannot be resolved
//! simply leaves the test unrelated, and a renamed fixture
//! (`@pytest.fixture(name=...)`) is not recorded.

use super::admission::PythonAssertionAdmission;
use super::module_constants::mentions_identifier;
use super::oracles::constant_truth;
use super::owners_tests::{decorator_names, test_imports};
use super::related_tests::{import_source_module_matches_owner, test_body_binds_local};
use super::source_utils::{SourceText, text_for_range};
use super::{PythonFixtureDef, PythonFramework, PythonImport, PythonOwner, PythonTest};
use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged, Stmt, UnaryOp};
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Most resolved fixture definitions attached to one test.
const MAX_FIXTURE_DEFS_PER_TEST: usize = 8;

/// Module-level `@pytest.fixture` functions of one file.
pub(super) fn collect_fixture_defs(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    module_imports: &[PythonImport],
) -> Vec<PythonFixtureDef> {
    let mut defs = Vec::new();
    let mut aliases = fixture_aliases(module_imports);
    let mut asyncio_aliases: Vec<String> = Vec::new();
    let binds_asyncio_module = binds_pytest_asyncio_module(statements, source);
    for stmt in statements {
        // An alias stops being pytest's decorator once a statement before the
        // decorated def rebinds the name (#10473), and starts again when a
        // later pytest import binds it.
        update_aliases_for_binding(stmt, &mut aliases);
        update_asyncio_aliases(stmt, source, &aliases, &mut asyncio_aliases);
        let (name, decorators, body, range) = match stmt {
            Stmt::FunctionDef(function) => (
                function.name.as_str(),
                &function.decorator_list,
                &function.body,
                function.range,
            ),
            Stmt::AsyncFunctionDef(function) => (
                function.name.as_str(),
                &function.decorator_list,
                &function.body,
                function.range,
            ),
            _ => continue,
        };
        if !is_plain_fixture(source, decorators, &aliases) {
            // A later def of the same name replaces the fixture as the
            // module attribute pytest collects, including a renamed
            // `@pytest.fixture(name=...)` def that is not itself recorded.
            defs.retain(|def: &PythonFixtureDef| def.binding != name);
            // A fixture renamed to `caplog` is recorded under that public
            // name so the captured-log readings see the override (#10418).
            // Other renamed fixtures stay unrecorded.
            if renames_to_caplog(decorators, &aliases) {
                defs.push(PythonFixtureDef {
                    name: "caplog".to_string(),
                    binding: name.to_string(),
                    file: file.to_path_buf(),
                    body_text: text_for_range(source, range),
                    imports: test_imports(file, module_imports, body),
                    literal_construction: None,
                    inert_tool: None,
                    literal_params: None,
                    isolated: false,
                    test_module_writes_late: false,
                    isolated_on_request: false,
                    scope_imports: Vec::new(),
                    client_fixture_chain: Vec::new(),
                    extra_decorators: decorators.len() > 1,
                    autouse: is_autouse(decorators, &aliases),
                    client_patch_possible: false,
                });
            }
            continue;
        }
        defs.push(PythonFixtureDef {
            name: name.to_string(),
            binding: name.to_string(),
            file: file.to_path_buf(),
            body_text: text_for_range(source, range),
            imports: test_imports(file, module_imports, body),
            literal_construction: literal_construction(
                stmt,
                statements,
                source,
                FixtureDecoratorNames {
                    aliases: &aliases,
                    asyncio_aliases: &asyncio_aliases,
                    binds_asyncio_module,
                },
                false,
            ),
            inert_tool: literal_construction(
                stmt,
                statements,
                source,
                FixtureDecoratorNames {
                    aliases: &aliases,
                    asyncio_aliases: &asyncio_aliases,
                    binds_asyncio_module,
                },
                true,
            )
            .filter(|class| is_inert_tool_import(statements, class)),
            literal_params: super::param_fixtures::literal_params(
                stmt,
                statements,
                source,
                |name| is_fixture_decorator_name(name, &aliases),
            ),
            isolated: false,
            test_module_writes_late: false,
            isolated_on_request: false,
            scope_imports: Vec::new(),
            client_fixture_chain: Vec::new(),
            extra_decorators: decorators.len() > 1,
            autouse: is_autouse(decorators, &aliases),
            client_patch_possible: false,
        });
    }
    defs
}

/// Track, statement by statement, which [`fixture_aliases`] are bound to
/// `pytest_asyncio.fixture` at this point of the module
/// (`from pytest_asyncio import fixture as afx`). Any other binding of the
/// name, including `from pytest import fixture as afx`, ends it.
fn update_asyncio_aliases(
    stmt: &Stmt,
    source: &str,
    aliases: &[String],
    asyncio_aliases: &mut Vec<String>,
) {
    // A conditional re-import can revoke an existing provider. Keep it only
    // when it survives every possible arm. A read of the alias binds nothing.
    if let Stmt::If(branch) = stmt {
        let condition = constant_truth(&branch.test);
        for (suite, reachable) in [
            (&branch.body, condition != Some(false)),
            (&branch.orelse, condition != Some(true)),
        ] {
            if reachable && !suite.is_empty() && !asyncio_aliases.is_empty() {
                let mut possible = asyncio_aliases.clone();
                for child in suite {
                    let mut child_aliases = aliases.to_vec();
                    update_aliases_for_binding(child, &mut child_aliases);
                    update_asyncio_aliases(child, source, &child_aliases, &mut possible);
                }
                asyncio_aliases.retain(|alias| possible.contains(alias));
            }
        }
    }
    if matches!(
        stmt,
        Stmt::Try(_)
            | Stmt::TryStar(_)
            | Stmt::For(_)
            | Stmt::AsyncFor(_)
            | Stmt::With(_)
            | Stmt::AsyncWith(_)
            | Stmt::While(_)
            | Stmt::Match(_)
            | Stmt::Delete(_)
    ) {
        let text = text_for_range(source, stmt.range());
        asyncio_aliases.retain(|alias| !mentions_identifier(&text, alias));
    }
    if let Stmt::ImportFrom(import) = stmt {
        let from_asyncio = import.level.is_none_or(|level| level.to_u32() == 0)
            && import
                .module
                .as_ref()
                .is_some_and(|module| module.as_str() == "pytest_asyncio");
        for name in &import.names {
            let local = name.asname.as_ref().unwrap_or(&name.name).to_string();
            asyncio_aliases.retain(|alias| *alias != local);
            if from_asyncio && name.name.as_str() == "fixture" {
                asyncio_aliases.push(local);
            }
        }
    }
    asyncio_aliases.retain(|alias| aliases.contains(alias));
}

/// `import pytest_asyncio` (no `as`) is the module's only binding of the
/// name, so `@pytest_asyncio.fixture` is that plugin's decorator.
fn binds_pytest_asyncio_module(statements: &[Stmt], source: &str) -> bool {
    let imports_module = statements.iter().any(|stmt| {
        matches!(stmt, Stmt::Import(import) if import.names.iter().any(|name| {
            name.name.as_str() == "pytest_asyncio" && name.asname.is_none()
        }))
    });
    imports_module && module_binding_count(statements, source, "pytest_asyncio") == Some(1)
}

/// The decorator spellings in effect at one fixture definition.
#[derive(Clone, Copy)]
struct FixtureDecoratorNames<'a> {
    /// Names bound to `pytest.fixture` or `pytest_asyncio.fixture`.
    aliases: &'a [String],
    /// The subset imported from `pytest_asyncio`.
    asyncio_aliases: &'a [String],
    /// [`binds_pytest_asyncio_module`], read once per file.
    binds_asyncio_module: bool,
}

/// Local names this file binds to pytest's fixture decorator with
/// `from pytest import fixture as fx` (also `pytest_asyncio`), so a decorator
/// spelled `@fx` is still a fixture (#10454).
fn fixture_aliases(imports: &[PythonImport]) -> Vec<String> {
    imports
        .iter()
        .filter(|import| {
            import.imported == "fixture"
                && matches!(import.source_module.as_str(), "pytest" | "pytest_asyncio")
        })
        // A later import that rebinds the same local name wins, so a shadowed
        // alias is not trusted (fail closed, as before aliases were read).
        .filter(|import| {
            imports
                .iter()
                .rev()
                .find(|other| other.alias == import.alias)
                .is_some_and(|last| last == *import)
        })
        .map(|import| import.alias.clone())
        .collect()
}

/// Apply the name bindings of one top-level statement to the fixture aliases:
/// an assignment, `def` or `class` of an alias drops it, and a pytest
/// `fixture` import (re)adds its local name. Other imports are already
/// resolved by `fixture_aliases` (last import wins).
fn update_aliases_for_binding(stmt: &Stmt, aliases: &mut Vec<String>) {
    let mut bound = Vec::new();
    match stmt {
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                target_names(target, &mut bound);
            }
        }
        // A bare annotation (`fx: object`) binds nothing.
        Stmt::AnnAssign(assign) if assign.value.is_some() => {
            target_names(&assign.target, &mut bound);
        }
        Stmt::AugAssign(assign) => target_names(&assign.target, &mut bound),
        Stmt::ClassDef(class) => bound.push(class.name.to_string()),
        Stmt::FunctionDef(function) => bound.push(function.name.to_string()),
        Stmt::AsyncFunctionDef(function) => bound.push(function.name.to_string()),
        Stmt::Import(import) => {
            for name in &import.names {
                // `import a.b` binds `a`; `import a.b as c` binds `c`.
                let local = name.asname.as_ref().map_or_else(
                    || name.name.split('.').next().unwrap_or_default().to_string(),
                    |alias| alias.to_string(),
                );
                bound.push(local);
            }
        }
        Stmt::ImportFrom(import) => {
            let from_pytest = import.level.is_none_or(|level| level.to_u32() == 0)
                && import
                    .module
                    .as_ref()
                    .is_some_and(|module| matches!(module.as_str(), "pytest" | "pytest_asyncio"));
            for name in &import.names {
                let local = name.asname.as_ref().unwrap_or(&name.name).to_string();
                if from_pytest && name.name.as_str() == "fixture" {
                    if !aliases.contains(&local) {
                        aliases.push(local);
                    }
                } else {
                    bound.push(local);
                }
            }
        }
        _ => {}
    }
    aliases.retain(|alias| !bound.contains(alias));
}

/// Plain names bound by an assignment target, including tuple/list unpacking.
fn target_names(target: &Expr, out: &mut Vec<String>) {
    match target {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::Starred(starred) => target_names(&starred.value, out),
        _ => {}
    }
}

fn is_fixture_decorator_name(name: &str, aliases: &[String]) -> bool {
    name == "fixture" || name.ends_with(".fixture") || aliases.iter().any(|alias| alias == name)
}

/// A `fixture` / `pytest.fixture` / `pytest_asyncio.fixture` decorator (or an
/// alias imported from them) that does not rename the fixture.
fn is_plain_fixture(source: &str, decorators: &[Expr], aliases: &[String]) -> bool {
    decorators.iter().any(|decorator| {
        let names = decorator_names(std::slice::from_ref(decorator));
        names
            .iter()
            .any(|name| is_fixture_decorator_name(name, aliases))
            && !text_for_range(source, decorator.range())
                .replace(' ', "")
                .contains("name=")
    })
}

/// A fixture decorator whose `autouse=` keyword is anything but a literal
/// `False`. A value this read cannot settle counts as autouse, so a reader
/// that refuses autouse fixtures fails closed (#19385).
fn is_autouse(decorators: &[Expr], aliases: &[String]) -> bool {
    decorators.iter().any(|decorator| {
        let Expr::Call(call) = decorator else {
            return false;
        };
        let is_fixture = decorator_names(std::slice::from_ref(decorator))
            .iter()
            .any(|name| is_fixture_decorator_name(name, aliases));
        is_fixture && call.keywords.iter().any(|keyword| {
            // `**options` may carry `autouse=True` or a `name=` (#23798).
            keyword.arg.is_none()
                || keyword.arg.as_ref().is_some_and(|arg| arg == "autouse")
                    && !matches!(
                        &keyword.value,
                        Expr::Constant(constant) if matches!(constant.value, Constant::Bool(false))
                    )
        })
    })
}

/// A fixture decorator whose `name=` keyword is the literal string `caplog`.
/// Only the parsed keyword counts: the text of `params=` or another argument
/// that spells it is data, not a registration name.
fn renames_to_caplog(decorators: &[Expr], aliases: &[String]) -> bool {
    decorators.iter().any(|decorator| {
        let Expr::Call(call) = decorator else {
            return false;
        };
        let is_fixture = decorator_names(std::slice::from_ref(decorator))
            .iter()
            .any(|name| is_fixture_decorator_name(name, aliases));
        is_fixture
            && call.keywords.iter().any(|keyword| {
                keyword.arg.as_ref().is_some_and(|arg| arg == "name")
                    && matches!(
                        &keyword.value,
                        Expr::Constant(constant)
                            if matches!(&constant.value, Constant::Str(text) if text == "caplog")
                    )
            })
    })
}

/// The class a fixture returns a fresh, literal-built instance of (#9619):
/// `@pytest.fixture` with no decorator arguments (so function scope, no
/// `params=` and no `autouse=`) on a synchronous def with no parameters whose
/// body is an optional docstring and `return Class(<literals>)`. Such a
/// fixture hands each test the same object `account = Account(100)` would
/// build in its body. A coroutine def counts only under
/// `pytest_asyncio.fixture`, which awaits it and hands the test its returned
/// value; plain `pytest.fixture` hands a coroutine def's test the un-awaited
/// coroutine unless the project configures asyncio auto mode. `None` for any
/// other shape, and when the file binds the fixture's name or the class name
/// more than once (or star-imports), since the value pytest registers is then
/// not the one read here.
fn literal_construction(
    stmt: &Stmt,
    statements: &[Stmt],
    source: &str,
    names: FixtureDecoratorNames<'_>,
    allow_request_param: bool,
) -> Option<String> {
    let aliases = names.aliases;
    let (function_name, decorator_list, args, function_body, coroutine) = match stmt {
        Stmt::FunctionDef(function) => (
            function.name.as_str(),
            &function.decorator_list,
            &function.args,
            &function.body,
            false,
        ),
        Stmt::AsyncFunctionDef(function) => (
            function.name.as_str(),
            &function.decorator_list,
            &function.args,
            &function.body,
            true,
        ),
        _ => return None,
    };
    let [decorator] = decorator_list.as_slice() else {
        return None;
    };
    let decorator_target = match decorator {
        Expr::Call(call) if call.args.is_empty() && call.keywords.is_empty() => &*call.func,
        // The inert-tool read also takes the explicit default
        // `scope="function"` (click's own `runner` spells it).
        Expr::Call(call)
            if allow_request_param
                && call.args.is_empty()
                && matches!(
                    call.keywords.as_slice(),
                    [keyword] if keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == "scope")
                        && matches!(
                            &keyword.value,
                            Expr::Constant(constant)
                                if matches!(&constant.value, Constant::Str(value) if value == "function")
                        )
                ) =>
        {
            &*call.func
        }
        Expr::Call(_) => return None,
        other => other,
    };
    let target_names = decorator_names(std::slice::from_ref(decorator_target));
    if !target_names
        .iter()
        .any(|name| is_fixture_decorator_name(name, aliases))
    {
        return None;
    }
    if coroutine
        && !target_names.iter().any(|name| {
            (name == "pytest_asyncio.fixture" && names.binds_asyncio_module)
                || (names.asyncio_aliases.iter().any(|alias| alias == name)
                    && aliases.iter().any(|alias| alias == name))
        })
    {
        return None;
    }
    // A lone unused `request` parameter (`def runner(request): return
    // CliRunner()`): the body is only a literal-argument call, so it cannot
    // read `request.param` or `request.node`.
    let lone_request = allow_request_param
        && matches!(
            args.args.as_slice(),
            [arg] if arg.def.arg.as_str() == "request" && arg.default.is_none()
        );
    if !args.posonlyargs.is_empty()
        || (!args.args.is_empty() && !lone_request)
        || args.vararg.is_some()
        || !args.kwonlyargs.is_empty()
        || args.kwarg.is_some()
    {
        return None;
    }
    let body = match function_body.as_slice() {
        [Stmt::Expr(docstring), rest @ ..]
            if matches!(
                &*docstring.value,
                Expr::Constant(constant) if matches!(constant.value, Constant::Str(_))
            ) =>
        {
            rest
        }
        body => body,
    };
    let [Stmt::Return(returned)] = body else {
        return None;
    };
    let Some(Expr::Call(call)) = returned.value.as_deref() else {
        return None;
    };
    let Expr::Name(class) = &*call.func else {
        return None;
    };
    // The inert-tool read keeps bare literals only; the instance read also
    // takes a display of literals (`Cart([3, 4])`), which builds the same
    // fresh value on every call as the inlined construction would.
    let literal: fn(&Expr) -> bool = if allow_request_param {
        is_literal_argument
    } else {
        is_literal_display_argument
    };
    if !call.args.iter().all(literal)
        || !call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && literal(&keyword.value))
    {
        return None;
    }
    let class = class.id.to_string();
    (module_binding_count(statements, source, function_name) == Some(1)
        && module_binding_count(statements, source, &class) == Some(1))
    .then_some(class)
}

/// A constant, or a signed numeric constant (`-1`).
pub(super) fn is_literal_argument(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::UnaryOp(op) if matches!(op.op, UnaryOp::USub | UnaryOp::UAdd) => matches!(
            &*op.operand,
            Expr::Constant(constant)
                if matches!(constant.value, Constant::Int(_) | Constant::Float(_))
        ),
        _ => false,
    }
}

/// A literal argument, or a list, tuple, set or dict display built only from
/// such arguments (`[3, 4]`, `(1, "a")`, `{"k": [1]}`). A display names no
/// variable and calls nothing, so each evaluation builds an equal fresh value.
/// A starred element, a `**` entry or a comprehension is not a display of
/// literals.
fn is_literal_display_argument(expr: &Expr) -> bool {
    match expr {
        Expr::List(list) => list.elts.iter().all(is_literal_display_argument),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_literal_display_argument),
        Expr::Set(set) => set.elts.iter().all(is_literal_display_argument),
        Expr::Dict(dict) => {
            dict.keys
                .iter()
                .all(|key| key.as_ref().is_some_and(is_literal_display_argument))
                && dict.values.iter().all(is_literal_display_argument)
        }
        other => is_literal_argument(other),
    }
}

/// How many top-level statements of a module bind `name`, or `None` when a
/// star import makes the module's bindings unknowable. A compound statement
/// (`if`, `try`, `for`, `with`, ...) or a bare expression counts as a binding
/// whenever its text spells the name: it may define or rebind it, and this
/// walk does not prove otherwise.
pub(super) fn module_binding_count(statements: &[Stmt], source: &str, name: &str) -> Option<usize> {
    let mut count = 0;
    for stmt in statements {
        let mut bound = Vec::new();
        match stmt {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    target_names(target, &mut bound);
                }
            }
            Stmt::AnnAssign(assign) if assign.value.is_some() => {
                target_names(&assign.target, &mut bound);
            }
            Stmt::AnnAssign(_) => {}
            Stmt::AugAssign(assign) => target_names(&assign.target, &mut bound),
            Stmt::ClassDef(class) => bound.push(class.name.to_string()),
            Stmt::FunctionDef(function) => bound.push(function.name.to_string()),
            Stmt::AsyncFunctionDef(function) => bound.push(function.name.to_string()),
            Stmt::Import(import) => {
                for alias in &import.names {
                    bound.push(alias.asname.as_ref().map_or_else(
                        || alias.name.split('.').next().unwrap_or_default().to_string(),
                        |local| local.to_string(),
                    ));
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    if alias.name.as_str() == "*" {
                        return None;
                    }
                    bound.push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            other => {
                if mentions_identifier(&text_for_range(source, other.range()), name) {
                    bound.push(name.to_string());
                }
            }
        }
        count += bound.iter().filter(|bound| *bound == name).count();
    }
    Some(count)
}

/// What a module can do to a fixture instance besides its recorded plain
/// fixtures (#9619), read for the test's module and every `conftest.py` up
/// its chain before a literal-construction fixture counts as isolated.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct FixtureSideEffects {
    /// Text, decorators included, of every fixture-decorated def that is not
    /// recorded as a plain fixture (a `name=` override) and of every
    /// top-level compound statement; a fixture name it spells is reachable.
    pub(super) texts: Vec<String>,
    /// Names the module binds at top level: an import or assignment of a
    /// fixture name in a nearer conftest replaces the resolved fixture.
    pub(super) bound: Vec<String>,
    /// `from M import y` imports other than pytest's own: an imported name
    /// may be a fixture (an autouse one included) that pytest registers.
    pub(super) from_imports: Vec<PythonImport>,
    /// The module can reach every fixture value without naming one, or bring
    /// in fixtures this walk cannot read: a star import, `pytest_plugins`,
    /// `pytestmark`, any `pytest_*` hook, a fixture that walks the request
    /// (`getfixturevalue`, `fixturenames`, `funcargs`, `node`), a `global`
    /// rebinding inside a def, or a module that only partly parsed.
    pub(super) opaque: bool,
    /// Names the module uses other than to import or construct them
    /// (`CliRunner.invoke = fake`, `setattr(CliRunner, ...)`): a class touched
    /// this way no longer builds the object a fixture's shape suggests (#11016).
    /// Only inert tool class names are kept: `inert_tool` is always one.
    pub(super) class_writes: Vec<String>,
    /// Dotted modules the file imports, plain and `from` alike, for the
    /// transitive read of what an imported workspace module does.
    pub(super) imported_modules: Vec<String>,
}

/// Request and item attributes through which a fixture reaches other
/// fixtures' values without spelling their names.
const REQUEST_WALKS: [&str; 5] = [
    "getfixturevalue",
    "fixturenames",
    "funcargs",
    "node",
    "_fixturemanager",
];

pub(super) fn collect_fixture_side_effects(
    source: &str,
    statements: &[Stmt],
    module_imports: &[PythonImport],
) -> FixtureSideEffects {
    let aliases = fixture_aliases(module_imports);
    let mut side = FixtureSideEffects {
        from_imports: module_imports
            .iter()
            .filter(|import| {
                !import.source_module.is_empty()
                    && !matches!(import.source_module.as_str(), "pytest" | "pytest_asyncio")
            })
            .cloned()
            .collect(),
        class_writes: super::module_constants::watched_names_used_beyond_construction(
            source,
            &|name| INERT_TOOL_CLASSES.iter().any(|(_, class)| *class == name),
        ),
        imported_modules: super::module_constants::imported_module_names(statements),
        ..FixtureSideEffects::default()
    };
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
                let (name, decorators) = match stmt {
                    Stmt::FunctionDef(function) => {
                        (function.name.as_str(), &function.decorator_list)
                    }
                    Stmt::AsyncFunctionDef(function) => {
                        (function.name.as_str(), &function.decorator_list)
                    }
                    Stmt::ClassDef(class) => (class.name.as_str(), &class.decorator_list),
                    _ => continue,
                };
                side.bound.push(name.to_string());
                // A def's range starts at `def`; its decorators come first.
                let start = decorators
                    .iter()
                    .map(|decorator| decorator.range().start())
                    .chain(std::iter::once(stmt.range().start()))
                    .min()
                    .unwrap_or_else(|| stmt.range().start());
                let text = text_for_range(source, TextRange::new(start, stmt.range().end()));
                let fixture_shaped = decorator_names(decorators)
                    .iter()
                    .any(|decorator| decorator.ends_with("fixture") || aliases.contains(decorator));
                side.opaque |= name.starts_with("pytest_")
                    || mentions_identifier(&text, "global")
                    || (fixture_shaped
                        && REQUEST_WALKS
                            .iter()
                            .any(|walk| mentions_identifier(&text, walk)));
                if fixture_shaped && !is_plain_fixture(source, decorators, &aliases) {
                    side.texts.push(text);
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    side.bound.push(alias.asname.as_ref().map_or_else(
                        || alias.name.split('.').next().unwrap_or_default().to_string(),
                        |local| local.to_string(),
                    ));
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    side.opaque |= alias.name.as_str() == "*";
                    side.bound
                        .push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::AugAssign(_) | Stmt::Expr(_) => {
                match stmt {
                    Stmt::Assign(assign) => {
                        for target in &assign.targets {
                            target_names(target, &mut side.bound);
                        }
                    }
                    Stmt::AnnAssign(assign) => target_names(&assign.target, &mut side.bound),
                    Stmt::AugAssign(assign) => target_names(&assign.target, &mut side.bound),
                    _ => {}
                }
                let text = text_for_range(source, stmt.range());
                side.opaque |= ["pytest_plugins", "pytestmark", "globals", "setattr"]
                    .iter()
                    .any(|name| mentions_identifier(&text, name));
            }
            other => {
                let text = text_for_range(source, other.range());
                side.opaque |= ["pytest_plugins", "pytestmark", "global"]
                    .iter()
                    .any(|name| mentions_identifier(&text, name));
                side.texts.push(text);
            }
        }
    }
    side
}

/// The side effects the workspace pass records for one parsed file: a file
/// with parse limitations may hold fixtures this walk never saw.
pub(super) fn side_effects_of(
    facts: &super::source_facts::PythonSourceFacts,
) -> FixtureSideEffects {
    let mut side = facts.fixture_side_effects.clone();
    side.opaque |= !facts.limitations.is_empty();
    side
}

/// What a fixture that runs before a route-client test could patch (#19385):
/// the client fixture, each fixture its application chain resolves through
/// (#14141), and the application names they hand along (an imported `app`
/// whose `dependency_overrides` an autouse fixture sets).
struct ClientPatchSubject {
    /// The client fixture's public name, as a patcher's parameter spells it.
    client: String,
    /// Chain fixture names and application names: any spelling may patch.
    app_names: Vec<String>,
    /// (binding, file) of the client fixture and its chain links, which
    /// spell each other by construction and so are not patchers.
    definitions: Vec<(String, PathBuf)>,
}

/// HTTP calls a fixture may make through the client without changing which
/// application serves the test's request.
pub(super) const CLIENT_REQUEST_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "request",
];

impl ClientPatchSubject {
    fn of(def: &PythonFixtureDef) -> Self {
        let mut app_names: Vec<String> = Vec::new();
        // A factory-built client (`TestClient(build_app())`) is patched by
        // rebinding the factory (#19407).
        if let Some(app) = super::route_client::fixture_client_app_name(&def.body_text) {
            app_names.push(app.spelled_name().to_string());
        }
        for link in &def.client_fixture_chain {
            app_names.push(link.name.clone());
            if let Some(returned) = super::route_client::fixture_returned_name(&link.body_text) {
                app_names.push(returned);
            }
        }
        app_names.retain(|name| name != &def.name);
        app_names.sort();
        app_names.dedup();
        let definitions = std::iter::once(def)
            .chain(&def.client_fixture_chain)
            .map(|member| (member.binding.clone(), member.file.clone()))
            .collect();
        Self {
            client: def.name.clone(),
            app_names,
            definitions,
        }
    }

    /// Whether fixture `other`, run before the test, may change the client
    /// or the application it serves. Taking the client and only sending it
    /// requests (`client.post("/login")`) changes neither; any other use of
    /// the client, or any spelling of the application or a chain fixture,
    /// may. A body this read cannot parse may.
    fn may_be_patched_by(&self, other: &PythonFixtureDef) -> bool {
        if self
            .definitions
            .iter()
            .any(|(binding, file)| binding == &other.binding && file == &other.file)
        {
            return false;
        }
        if self
            .app_names
            .iter()
            .any(|name| mentions_identifier(&other.body_text, name))
        {
            return true;
        }
        if !mentions_identifier(&other.body_text, &self.client) {
            return false;
        }
        let Some(body) = fixture_statements_text(&other.body_text) else {
            return true;
        };
        client_uses_other_than_requests(body, &self.client)
    }
}

/// The text of a fixture definition after its signature, so a parameter
/// spelling is not read as a use. `None` when the text does not parse as one
/// function definition.
fn fixture_statements_text(body_text: &str) -> Option<&str> {
    let Ok(Mod::Module(module)) = parse(body_text, Mode::Module, "<python-fixture-body>") else {
        return None;
    };
    let first = match module.body.first() {
        Some(Stmt::FunctionDef(function)) => function.body.first(),
        Some(Stmt::AsyncFunctionDef(function)) => function.body.first(),
        _ => return None,
    }?;
    body_text.get(usize::from(first.range().start())..)
}

/// Whether `client` appears in `body` other than as the receiver of a
/// request method call (`client.get(`) or as a whole `return`/`yield` value,
/// which hands the test the client it already gets.
fn client_uses_other_than_requests(body: &str, client: &str) -> bool {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    body.match_indices(client).any(|(start, _)| {
        let end = start + client.len();
        let whole_word = !body[..start].chars().next_back().is_some_and(is_word)
            && !body[end..].chars().next().is_some_and(is_word);
        if !whole_word {
            return false;
        }
        let line_start = body[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = body[end..].find('\n').map_or(body.len(), |at| end + at);
        let line = body[line_start..line_end].trim();
        if line == format!("return {client}") || line == format!("yield {client}") {
            return false;
        }
        let rest = &body[end..];
        !CLIENT_REQUEST_METHODS.iter().any(|method| {
            rest.strip_prefix('.')
                .and_then(|after| after.strip_prefix(method))
                .is_some_and(|after| after.starts_with('('))
        })
    })
}

/// Whether an autouse fixture that pytest can run for a test in `test_file`
/// may patch the route-client fixture or its application before the request
/// (#19385; see [`ClientPatchSubject::may_be_patched_by`]). The fixture can live in the test's module, in a
/// conftest up its chain, or in a workspace module any of those imports,
/// transitively. An imported module or conftest this read cannot fully parse
/// counts as one that may, so the reading fails closed.
fn autouse_may_patch_client(
    test_file: &Path,
    subject: &ClientPatchSubject,
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
    side_by_file: &BTreeMap<PathBuf, FixtureSideEffects>,
    module_files: &ModuleFiles<'_>,
) -> bool {
    let spells_client = |file: &PathBuf| {
        defs_by_file.get(file).is_some_and(|defs| {
            defs.iter()
                .any(|other| other.autouse && subject.may_be_patched_by(other))
        })
    };
    let scope: Vec<PathBuf> = std::iter::once(test_file.to_path_buf())
        .chain(conftest_chain(test_file))
        .collect();
    // A conftest that registers fixtures this read cannot see (a star import,
    // `pytest_plugins`, a hook) may hold such an autouse fixture.
    if scope.iter().any(spells_client)
        || scope
            .iter()
            .skip(1)
            .any(|file| side_by_file.get(file).is_some_and(|side| side.opaque))
    {
        return true;
    }
    let mut pending: Vec<&str> = scope
        .iter()
        .filter_map(|file| side_by_file.get(file))
        .flat_map(|side| side.imported_modules.iter().map(String::as_str))
        .collect();
    let mut seen_modules = BTreeSet::new();
    let mut seen_files: BTreeSet<&PathBuf> = scope.iter().collect();
    while let Some(module) = pending.pop() {
        if module.is_empty() || !seen_modules.insert(module) {
            continue;
        }
        for &file in module_files.files(module) {
            if !seen_files.insert(file) {
                continue;
            }
            let Some(side) = side_by_file.get(file) else {
                continue;
            };
            if side.opaque || spells_client(file) {
                return true;
            }
            pending.extend(side.imported_modules.iter().map(String::as_str));
        }
    }
    false
}

/// Mark each attached literal-construction fixture that nothing else visible
/// to the test can reach (#9619), and record the `from` imports of its scope
/// (the test's module and every `conftest.py` up its chain) for the owner
/// check. A fixture is isolated when every chain conftest that exists was
/// read, no scope file is opaque, no other fixture or statement in the scope
/// spells its name (an autouse fixture that takes `account` could deposit
/// into it first), and no scope file but its own binds the name (a nearer
/// conftest's `from helpers import account` replaces it). A third-party
/// plugin fixture outside the workspace is not visible to this read.
pub(super) fn mark_isolated_fixture_defs<'src>(
    tests: &mut [PythonTest],
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
    side_by_file: &BTreeMap<PathBuf, FixtureSideEffects>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
    read_source: impl Fn(&Path) -> Option<&'src str>,
) {
    let module_files = ModuleFiles::new(side_by_file);
    // Tests of one file share a scope, so the answer is per (file, fixture).
    // The second part names the other fixtures that spell this one but can
    // only run for a test that asks for them (`None`: one of them may run
    // for any test).
    type Scope = (bool, Option<Vec<String>>, Vec<(PathBuf, PythonImport)>);
    let mut cache: BTreeMap<(PathBuf, PathBuf, String), Scope> = BTreeMap::new();
    let mut late_writers: BTreeMap<PathBuf, bool> = BTreeMap::new();
    // For the on-request reading (#23798): which fixtures spell each word,
    // and whether any file read for fixtures spells a request walk. A plain
    // helper can ask for a fixture by a name no fixture body shows
    // (`request.getfixturevalue(kind + "_account")`).
    let all_defs: Vec<&PythonFixtureDef> = defs_by_file.values().flatten().collect();
    let spelled_by = std::cell::OnceCell::new();
    let spelled_by = || {
        spelled_by.get_or_init(|| {
            let mut index: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
            for (at, other) in all_defs.iter().enumerate() {
                for word in other
                    .body_text
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                    .filter(|word| !word.is_empty())
                {
                    let ids = index.entry(word).or_default();
                    if ids.last() != Some(&at) {
                        ids.push(at);
                    }
                }
            }
            index
        })
    };
    let request_walk_spelled = std::cell::OnceCell::new();
    let request_walk_spelled = || {
        *request_walk_spelled.get_or_init(|| {
            side_by_file.keys().chain(defs_by_file.keys()).any(|file| {
                read_source(file).is_some_and(|source| {
                    [
                        "getfixturevalue",
                        "fixturenames",
                        "funcargs",
                        "_fixturemanager",
                        "_get_active_fixturedef",
                        "_arg2fixturedefs",
                        "_fixtureinfo",
                        "getattr(request",
                    ]
                    .iter()
                    .any(|walk| source.contains(walk))
                })
            })
        })
    };
    let mut monkeypatch_scopes = BTreeMap::new();
    let mut monkeypatch_files = BTreeMap::new();
    let mut client_patch_cache: BTreeMap<(PathBuf, PathBuf, String), bool> = BTreeMap::new();
    for test in tests {
        let test_file = test.file.clone();
        // A parameter named monkeypatch may be supplied by a user fixture,
        // a fixture alias, a plugin or an unread conftest instead of pytest.
        if test.fixtures.iter().any(|name| name == "monkeypatch")
            && (test.body_text.contains("setenv") || test.body_text.contains("delenv"))
        {
            test.constant_rebinding.builtin_monkeypatch = *monkeypatch_scopes
                .entry(test_file.clone())
                .or_insert_with(|| {
                    module_files.files("os").is_empty()
                        && std::iter::once(test_file.clone())
                            .chain(conftest_chain(&test_file))
                            .all(|file| {
                                !is_unreadable_conftest(&file)
                                    && side_by_file.get(&file).is_none_or(|side| {
                                        !side.opaque
                                            && !side.bound.iter().any(|name| name == "monkeypatch")
                                            && side.texts.is_empty()
                                            && side.from_imports.iter().all(|import| {
                                                import_brings_no_fixture(
                                                    import,
                                                    defs_by_file,
                                                    side_by_file,
                                                    &module_files,
                                                )
                                            })
                                    })
                                    // Last: this one parses the file.
                                    && *monkeypatch_files.entry(file.clone()).or_insert_with(|| {
                                        read_source(&file).is_none_or(|source| {
                                            super::environment_default::plain_fixture_scope(
                                                &file, source,
                                            )
                                        })
                                    })
                            })
                });
        }
        // A requested fixture runs before the test body, so one that may
        // patch a route-client fixture or its app changes the client the test
        // gets; so may an autouse fixture in scope.
        let client_patch: Vec<Option<bool>> = test
            .fixture_defs
            .iter()
            .map(|def| {
                super::route_client::fixture_client_app_name(&def.body_text)?;
                let subject = ClientPatchSubject::of(def);
                let requested_patch = test
                    .fixture_defs
                    .iter()
                    .any(|other| subject.may_be_patched_by(other));
                Some(
                    requested_patch
                        || *client_patch_cache
                            .entry((test_file.clone(), def.file.clone(), def.name.clone()))
                            .or_insert_with(|| {
                                autouse_may_patch_client(
                                    &test_file,
                                    &subject,
                                    defs_by_file,
                                    side_by_file,
                                    &module_files,
                                )
                            }),
                )
            })
            .collect();
        // A module-level client is patched the same ways (#20397).
        if !test.constant_rebinding.module_route_clients.is_empty() {
            let unreadable = conftest_chain(&test_file).any(|file| is_unreadable_conftest(&file));
            let kept: Vec<_> = test
                .constant_rebinding
                .module_route_clients
                .iter()
                .filter(|client| {
                    let subject = ClientPatchSubject {
                        client: client.name.clone(),
                        app_names: vec![client.application.spelled_name().to_string()],
                        definitions: Vec::new(),
                    };
                    !unreadable
                        && !test
                            .fixture_defs
                            .iter()
                            .any(|other| subject.may_be_patched_by(other))
                        && !autouse_may_patch_client(
                            &test_file,
                            &subject,
                            defs_by_file,
                            side_by_file,
                            &module_files,
                        )
                })
                .cloned()
                .collect();
            test.constant_rebinding.module_route_clients = std::sync::Arc::new(kept);
        }
        let (decorators, body_text) = (&test.decorators, &test.body_text);
        let module_level = test.qualified_name == test.name;
        let module_opaque = test.constant_rebinding.module_opaque;
        for (def, patch) in test.fixture_defs.iter_mut().zip(client_patch) {
            if let Some(patch) = patch {
                def.client_patch_possible = patch;
            }
            if def.literal_construction.is_none()
                && def.inert_tool.is_none()
                && def.literal_params.is_none()
                && !super::route_client::simple_client_fixture(&def.body_text)
            {
                continue;
            }
            let key = (test_file.clone(), def.file.clone(), def.binding.clone());
            let (isolated, on_request, scope_imports) = cache
                .entry(key)
                .or_insert_with(|| {
                    let mut scope_imports = Vec::new();
                    let mut spellers: Vec<&PythonFixtureDef> = Vec::new();
                    let mut scope_modules: Vec<String> = Vec::new();
                    let isolated = std::iter::once(test_file.clone())
                        .chain(conftest_chain(&test_file))
                        .all(|file| {
                            if file != test_file && is_unreadable_conftest(&file) {
                                return false;
                            }
                            if let Some(side) = side_by_file.get(&file) {
                                scope_modules.extend(side.imported_modules.iter().cloned());
                                // An import whose workspace modules define no
                                // fixture cannot bring one into the scope, so
                                // the owner check need not see it.
                                scope_imports.extend(
                                    side.from_imports
                                        .iter()
                                        .filter(|import| {
                                            !import_brings_no_fixture(
                                                import,
                                                defs_by_file,
                                                side_by_file,
                                                &module_files,
                                            )
                                        })
                                        .map(|import| (file.clone(), import.clone())),
                                );
                                if side.opaque
                                    || def
                                        .inert_tool
                                        .as_ref()
                                        .is_some_and(|class| side.class_writes.contains(class))
                                    || side
                                        .texts
                                        .iter()
                                        .any(|text| mentions_identifier(text, &def.name))
                                    || (file != def.file && side.bound.contains(&def.name))
                                {
                                    return false;
                                }
                            }
                            if let Some(defs) = defs_by_file.get(&file) {
                                spellers.extend(defs.iter().filter(|other| {
                                    !(other.file == def.file && other.binding == def.binding)
                                        && mentions_identifier(&other.body_text, &def.name)
                                }));
                            }
                            true
                        });
                    // Another fixture that takes this one (`he_pm(request, pm)`)
                    // reaches a test only when something asks for it. It is
                    // left to the test's own text when it is a plain fixture
                    // no other fixture and no module-level statement of the
                    // scope spells (#23798).
                    let tool_untouched = def.inert_tool.as_ref().is_none_or(|class| {
                        !imported_modules_may_touch_fixture(
                            &scope_modules,
                            &def.name,
                            class,
                            defs_by_file,
                            side_by_file,
                            &module_files,
                        )
                    });
                    let on_request = (isolated
                        && tool_untouched
                        && !spellers.is_empty()
                        && !request_walk_spelled()
                        && spellers.iter().all(|speller| {
                            !speller.autouse
                                && !speller.extra_decorators
                                && speller.binding == speller.name
                                && !PYTEST_FIXTURE_NAMES
                                    .split_ascii_whitespace()
                                    .any(|name| name == speller.name)
                                && !mentions_identifier(&def.body_text, &speller.name)
                                // A fixture of any file can be brought into
                                // the scope by an alias or a plugin option.
                                && spelled_by().get(speller.name.as_str()).is_none_or(|ids| {
                                    ids.iter().all(|&at| {
                                        all_defs[at].file == speller.file
                                            && all_defs[at].binding == speller.binding
                                    })
                                })
                                && std::iter::once(test_file.clone())
                                    .chain(conftest_chain(&test_file))
                                    .all(|file| {
                                        side_by_file.get(&file).is_none_or(|side| {
                                            !side.texts.iter().any(|text| {
                                                mentions_identifier(text, &speller.name)
                                            })
                                        })
                                    })
                        }))
                    .then(|| {
                        spellers
                            .iter()
                            .map(|speller| speller.name.clone())
                            .collect::<Vec<_>>()
                    });
                    let isolated = isolated && spellers.is_empty();
                    // A name imported into the scope can be an autouse fixture
                    // defined in a workspace module that spells this one (#11016);
                    // the tool read refuses it, unlike the owner-module rule.
                    let isolated = isolated && tool_untouched;
                    (isolated, on_request, scope_imports)
                })
                .clone();
            // The test asks for a fixture by a parameter, a `usefixtures`
            // mark or `getfixturevalue`; each spells the name in its text,
            // and a decorated test is not read.
            def.isolated_on_request = !isolated
                && on_request.is_some_and(|names| {
                    module_level && decorators.is_empty() && {
                        let words: std::collections::BTreeSet<&str> = body_text
                            .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                            .collect();
                        names.iter().all(|name| !words.contains(name.as_str()))
                    }
                });
            def.isolated = isolated || def.isolated_on_request;
            def.scope_imports = scope_imports;
            def.test_module_writes_late = module_opaque
                && def.file != test_file
                && def.literal_construction.is_some()
                && *late_writers.entry(test_file.clone()).or_insert_with(|| {
                    let pytest_monkeypatch =
                        !defs_by_file.values().flatten().any(|other| {
                            other.name == "monkeypatch" || other.binding == "monkeypatch"
                        }) && std::iter::once(test_file.clone())
                            .chain(conftest_chain(&test_file))
                            .all(|file| {
                                side_by_file.get(&file).is_none_or(|side| {
                                    !side.bound.iter().any(|name| name == "monkeypatch")
                                })
                            });
                    read_source(&test_file).is_some_and(|source| {
                        dynamic_writers_run_late(&test_file, source, pytest_monkeypatch)
                    })
                });
        }
    }
}

/// Public top-level modules of the Python standard library (CPython 3.13
/// `sys.stdlib_module_names`, without the interpreter's own `test` package
/// and the bundled applications). None of them defines a pytest fixture.
const STDLIB_MODULES: &str = "\
    __future__ abc argparse array ast asyncio atexit base64 bdb binascii bisect builtins \
    bz2 cProfile calendar cmath cmd code codecs codeop collections colorsys compileall \
    concurrent configparser contextlib contextvars copy copyreg csv ctypes curses \
    dataclasses datetime dbm decimal difflib dis doctest email encodings ensurepip enum \
    errno faulthandler fcntl filecmp fileinput fnmatch fractions ftplib functools gc \
    genericpath getopt getpass gettext glob graphlib grp gzip hashlib heapq hmac html \
    http imaplib importlib inspect io ipaddress itertools json keyword linecache locale \
    logging lzma mailbox marshal math mimetypes mmap modulefinder msvcrt multiprocessing \
    netrc nt ntpath nturl2path numbers opcode operator optparse os pathlib pdb pickle \
    pickletools pkgutil platform plistlib poplib posix posixpath pprint profile pstats \
    pty pwd py_compile pyclbr pydoc pyexpat queue quopri random re readline reprlib \
    resource rlcompleter runpy sched secrets select selectors shelve shlex shutil signal \
    site smtplib socket socketserver sqlite3 sre_compile sre_constants sre_parse ssl \
    stat statistics string stringprep struct subprocess symtable sys sysconfig syslog \
    tabnanny tarfile tempfile termios textwrap threading time timeit tkinter token \
    tokenize tomllib trace traceback tracemalloc tty turtle types typing unicodedata \
    unittest urllib uuid venv warnings wave weakref webbrowser winreg winsound wsgiref \
    xml xmlrpc zipapp zipfile zipimport zlib zoneinfo";

/// Whether `head`, the first segment of a dotted module, names a
/// standard-library module.
pub(super) fn is_stdlib_module(head: &str) -> bool {
    STDLIB_MODULES
        .split_ascii_whitespace()
        .any(|module| module == head)
}

/// The workspace files that a dotted module name can load, indexed once per
/// run. A file answers to module `a.b` when its normalized path is, or ends
/// in `/` followed by, `a/b.py` or `a/b/__init__.py`. The import-closure walks
/// below resolve thousands of module names, and rescanning every workspace
/// file for each one made a large workspace's warm check about five times
/// slower (pandas: 3.7 s to 20 s).
pub(super) struct ModuleFiles<'f> {
    by_module: HashMap<String, Vec<&'f PathBuf>>,
}

impl<'f> ModuleFiles<'f> {
    pub(super) fn new(side_by_file: &'f BTreeMap<PathBuf, FixtureSideEffects>) -> Self {
        let mut by_module: HashMap<String, Vec<&'f PathBuf>> = HashMap::new();
        for file in side_by_file.keys() {
            let normalized = super::normalized_path(file);
            // The whole path and every part after a `/`: the suffixes a
            // module path may equal or end the file's path at.
            let tails = std::iter::once(normalized.as_str()).chain(
                normalized
                    .match_indices('/')
                    .map(|(at, _)| &normalized[at + 1..]),
            );
            for tail in tails {
                let paths = [tail.strip_suffix("/__init__.py"), tail.strip_suffix(".py")];
                // A module's dots all become `/`, so a path part holding a
                // dot answers to no module name.
                for path in paths
                    .into_iter()
                    .flatten()
                    .filter(|path| !path.contains('.'))
                {
                    let files = by_module.entry(path.replace('/', ".")).or_default();
                    if files.last() != Some(&file) {
                        files.push(file);
                    }
                }
            }
        }
        Self { by_module }
    }

    /// The files `module` loads, in the workspace map's order.
    pub(super) fn files(&self, module: &str) -> &[&'f PathBuf] {
        self.by_module.get(module).map_or(&[], Vec::as_slice)
    }
}

/// Most workspace modules read behind one scope import before the read gives
/// up and leaves the import to the owner check.
const MAX_FIXTURE_FREE_MODULES: usize = 256;

/// Whether `from M import y` cannot bring a pytest fixture into the scope:
/// `M` is an absolute import that resolves to a workspace module, and neither
/// it, `M.y`, nor any workspace module they import in turn defines a fixture,
/// imports pytest (the only way to build one), or is opaque. A fixture pytest
/// registers from an imported name is a fixture some module defined, so a
/// closure without one hands the conftest plain objects only. A
/// standard-library module no workspace file shadows brings none either.
/// Fails closed for an unresolved relative import, any other module outside
/// the workspace (named by the scope import or anywhere in the closure, since a
/// third-party module can hand a fixture on), and a closure larger than
/// [`MAX_FIXTURE_FREE_MODULES`].
fn import_brings_no_fixture(
    import: &PythonImport,
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
    side_by_file: &BTreeMap<PathBuf, FixtureSideEffects>,
    module_files: &ModuleFiles<'_>,
) -> bool {
    let root = import.source_module.as_str();
    if root.is_empty() || root.starts_with('.') || import.imported == "*" {
        return false;
    }
    let files_of = |module: &str| module_files.files(module);
    // A standard-library name no workspace file answers to is the standard
    // library's module, which defines no pytest fixture.
    let unshadowed_stdlib = |module: &str| {
        let head = module.split('.').next().unwrap_or(module);
        is_stdlib_module(head) && files_of(head).is_empty() && files_of(module).is_empty()
    };
    if files_of(root).is_empty() {
        return unshadowed_stdlib(root);
    }
    let submodule = format!("{root}.{}", import.imported);
    let mut pending: Vec<&str> = vec![root, submodule.as_str()];
    let mut seen_modules: BTreeSet<&str> = BTreeSet::new();
    let mut seen_files: BTreeSet<&PathBuf> = BTreeSet::new();
    while let Some(module) = pending.pop() {
        if module.is_empty() || !seen_modules.insert(module) {
            continue;
        }
        if seen_modules.len() > MAX_FIXTURE_FREE_MODULES {
            return false;
        }
        let head = module.trim_start_matches('.');
        let head = head.split('.').next().unwrap_or(head);
        if head.starts_with("pytest") || head.starts_with("_pytest") || head == "conftest" {
            return false;
        }
        let files = files_of(module);
        if files.is_empty() {
            // `M.name` for a name `M` binds is read with `M`. Any other
            // module is outside the workspace: only the standard library is
            // known to hand over no fixture.
            let parent_in_workspace = module
                .rsplit_once('.')
                .is_some_and(|(parent, _)| !files_of(parent).is_empty());
            if !parent_in_workspace && !unshadowed_stdlib(module) {
                return false;
            }
        }
        // Loading `a.b.c` runs `a/__init__.py` and `a/b/__init__.py` first,
        // and a name read off a parent package is whatever they bound.
        // A parent with no fixture facts of its own has nothing to read.
        let mut parent = module;
        while let Some((prefix, _)) = parent.rsplit_once('.') {
            if !files_of(prefix).is_empty() {
                pending.push(prefix);
            }
            parent = prefix;
        }
        for &file in files {
            if !seen_files.insert(file) {
                continue;
            }
            let Some(side) = side_by_file.get(file) else {
                continue;
            };
            if side.opaque || defs_by_file.get(file).is_some_and(|defs| !defs.is_empty()) {
                return false;
            }
            pending.extend(side.imported_modules.iter().map(String::as_str));
        }
    }
    true
}

/// Whether a workspace module the scope imports, directly or through the
/// modules it imports in turn, spells `fixture` in a fixture or compound
/// statement, touches the tool `class`, or cannot be read through (opaque).
/// An imported autouse fixture that takes `fixture`, or an import-time patch
/// of the class, could change what the test receives, so the scope is not
/// isolated. A module outside the workspace is not visible to this read.
fn imported_modules_may_touch_fixture(
    modules: &[String],
    fixture: &str,
    class: &str,
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
    side_by_file: &BTreeMap<PathBuf, FixtureSideEffects>,
    module_files: &ModuleFiles<'_>,
) -> bool {
    let mut pending: Vec<&str> = modules.iter().map(String::as_str).collect();
    let mut seen_modules = BTreeSet::new();
    let mut seen_files: BTreeSet<&PathBuf> = BTreeSet::new();
    while let Some(module) = pending.pop() {
        // The module that defines the tool class names it everywhere (its
        // own `class CliRunner`); it is the tool, not a patch of it.
        if module.is_empty()
            || INERT_TOOL_CLASSES.iter().any(|(tool_module, name)| {
                *name == class
                    && (module == *tool_module || module.starts_with(&format!("{tool_module}.")))
            })
            || !seen_modules.insert(module)
        {
            continue;
        }
        for &file in module_files.files(module) {
            let Some(side) = side_by_file.get(file) else {
                continue;
            };
            if !seen_files.insert(file) {
                continue;
            }
            if side.opaque
                || side.class_writes.iter().any(|name| name == class)
                || side
                    .texts
                    .iter()
                    .any(|text| mentions_identifier(text, fixture))
                || defs_by_file.get(file).is_some_and(|defs| {
                    defs.iter()
                        .any(|def| mentions_identifier(&def.body_text, fixture))
                })
            {
                return true;
            }
            pending.extend(side.imported_modules.iter().map(String::as_str));
        }
    }
    false
}

/// Withdraws the on-request reading (#23798) from tests under a pytest
/// inifile that spells `usefixtures`: the option runs a fixture for a test
/// that never names it.
pub(super) fn withhold_on_request_under_usefixtures(
    tests: &mut [PythonTest],
    mut names_usefixtures: impl FnMut(&Path) -> bool,
) {
    let mut by_dir: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for test in tests {
        if !test.fixture_defs.iter().any(|def| def.isolated_on_request) {
            continue;
        }
        let dir = test.file.parent().unwrap_or(Path::new("")).to_path_buf();
        let named = *by_dir
            .entry(dir.clone())
            .or_insert_with(|| names_usefixtures(&dir));
        if named {
            for def in &mut test.fixture_defs {
                if def.isolated_on_request {
                    def.isolated_on_request = false;
                    def.isolated = false;
                }
            }
        }
    }
}

/// Fixtures pytest itself provides. A workspace fixture of one of these
/// names replaces it for every fixture that asks for it, pytest's own
/// included (`tmp_path` asks for `tmp_path_factory`).
const PYTEST_FIXTURE_NAMES: &str = "\
    cache capfd capfdbinary caplog capsys capsysbinary capteesys doctest_namespace \
    monkeypatch pytestconfig pytester record_property record_testsuite_property \
    record_xml_attribute recwarn request subtests testdir tmp_path tmp_path_factory \
    tmpdir tmpdir_factory";

/// Whether every dynamic namespace writer of a test module (`setattr`,
/// `__dict__`, `globals`, ...) sits in the body of a top-level `def` that
/// nothing else in the file names (#23798). Such a body runs when pytest
/// calls the test, after the module's fixtures were collected, so it cannot
/// put a fixture of some name into the module. The text outside those bodies
/// (module level, class bodies, decorators, defaults) must hold no writer,
/// and a `def` whose body holds one must be spelled once in the file, so no
/// import-time statement or other function can call it. A file that does
/// not parse answers `false`.
fn dynamic_writers_run_late(file: &Path, source: &str, pytest_monkeypatch: bool) -> bool {
    let Ok(module) = super::module_parse::parse_module_shared(file, source) else {
        return false;
    };
    let Mod::Module(module) = &*module else {
        return false;
    };
    // The file with each accepted body's restored writes blanked. The whole
    // text is scanned once at the end, so a writer a body reaches through a
    // module-level import (`patch`) is still seen.
    let mut remaining = source.as_bytes().to_vec();
    let mut spellings: Option<BTreeMap<&str, usize>> = None;
    for stmt in &module.body {
        let (name, args, body, end) = match stmt {
            Stmt::FunctionDef(function) => (
                &function.name,
                &function.args,
                &function.body,
                function.range.end(),
            ),
            Stmt::AsyncFunctionDef(function) => (
                &function.name,
                &function.args,
                &function.body,
                function.range.end(),
            ),
            _ => continue,
        };
        let Some(first) = body.first() else {
            return false;
        };
        let (start, end) = (usize::from(first.range().start()), usize::from(end));
        let Some(body_text) = source.get(start..end) else {
            return false;
        };
        if !super::module_constants::text_writes_namespace_dynamically(body_text) {
            continue;
        }
        let spellings = spellings.get_or_insert_with(|| {
            let mut counts = BTreeMap::new();
            for word in source.split(|c: char| !(c == '_' || c.is_alphanumeric())) {
                *counts.entry(word).or_insert(0) += 1;
            }
            counts
        });
        if spellings.get(name.as_str()) != Some(&1) {
            return false;
        }
        // The body runs before later tests, so what it writes must be gone
        // when it returns: only pytest's own `monkeypatch` parameter, which
        // undoes its writes at teardown, and a membership read of a
        // `__dict__` are accepted.
        let monkeypatch = pytest_monkeypatch
            && args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
                .any(|arg| arg.def.arg.as_str() == "monkeypatch" && arg.default.is_none())
            && super::module_constants::function_binds_name_once(args, body, "monkeypatch")
            // A comprehension, a lambda, a nested def or a class body can
            // bind the name to another object without a statement the
            // scope walk counts.
            && !body_text.lines().any(|line| {
                let binds_after = |word: &str| {
                    line.split(word)
                        .skip(1)
                        .any(|rest| rest.split(':').next().unwrap_or(rest).contains("monkeypatch"))
                };
                binds_after("def ")
                    || binds_after("lambda")
                    || line.split("for ").skip(1).any(|rest| {
                        rest.split(" in ")
                            .next()
                            .unwrap_or(rest)
                            .contains("monkeypatch")
                    })
                    || line
                        .split("monkeypatch")
                        .skip(1)
                        .any(|rest| {
                            let rest = rest.trim_start();
                            rest.starts_with('=') && !rest.starts_with("==")
                        })
            });
        let restored = without_restored_writes(body_text, monkeypatch);
        if restored.len() != end - start {
            return false;
        }
        remaining[start..end].copy_from_slice(restored.as_bytes());
    }
    String::from_utf8(remaining)
        .is_ok_and(|text| !super::module_constants::text_writes_namespace_dynamically(&text))
}

/// `body` with the writers that leave nothing behind blanked: a
/// `monkeypatch.setattr` / `delattr` / `setitem` / `delitem` call when
/// `monkeypatch` is the function's own parameter (pytest restores each at
/// teardown), and the statement `assert "name" in <dotted name>.__dict__`
/// (or `not in`), which only reads. Any other spelling stays for the writer
/// scan.
fn without_restored_writes(body: &str, monkeypatch: bool) -> String {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    let mut text = body.as_bytes().to_vec();
    let mut blank = |start: usize, len: usize| {
        for byte in &mut text[start..start + len] {
            *byte = b' ';
        }
    };
    if monkeypatch {
        for method in ["setattr", "delattr", "setitem", "delitem"] {
            let call = format!("monkeypatch.{method}(");
            for (at, _) in body.match_indices(&call) {
                if !body[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| word(c) || c == '.')
                {
                    blank(at + "monkeypatch.".len(), method.len());
                }
            }
        }
    }
    // `assert "name" in module.__dict__` and its `not in` form, alone on a
    // line: the dictionary is only asked a question.
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let statement = line.trim();
        let read = statement
            .strip_prefix("assert ")
            .and_then(|rest| rest.strip_suffix(".__dict__"))
            .and_then(|rest| rest.rsplit_once(" in "))
            .is_some_and(|(probe, receiver)| {
                let probe = probe.strip_suffix(" not").unwrap_or(probe).trim();
                let quoted = |quote: char| {
                    probe
                        .strip_prefix(quote)
                        .and_then(|rest| rest.strip_suffix(quote))
                        .is_some_and(|name| !name.is_empty() && name.chars().all(word))
                };
                (quoted('"') || quoted('\''))
                    && !receiver.is_empty()
                    && receiver
                        .split('.')
                        .all(|part| !part.is_empty() && part.chars().all(word))
            });
        if read && let Some(at) = line.find(".__dict__") {
            blank(offset + at + 1, "__dict__".len());
        }
        offset += line.len();
    }
    String::from_utf8(text).unwrap_or_else(|_| body.to_string())
}

/// A fixture that hands the test a fresh `OwnerClass(<literals>)` (#9619):
/// an isolated plain fixture returning a literal-built instance of the
/// method owner's class, imported under its own name from the owner's
/// module. The test then reads exactly what `account = Account(100)` in its
/// body would give it, so the fixture hides no discriminator or expected
/// value, and the fixture name is a receiver bound to the owner class.
/// Shared by the `unresolved_pytest_fixture` limit and receiver identity
/// (`related_tests.rs`). Module-level tests only (a class-level fixture
/// override is not recorded), and the test must not rebind the parameter,
/// carry a decorator other than a pytest mark, or have its module bind the
/// name over a conftest fixture.
pub(super) fn literal_owner_instance_fixture(
    test: &PythonTest,
    owner: &PythonOwner,
    fixture: &str,
) -> bool {
    if !matches!(owner.owner_kind, Some(OwnerKind::Method))
        || test.framework != PythonFramework::Pytest
        || test.parametrized
        || test.qualified_name != test.name
    {
        return false;
    }
    let Some((class, _)) = owner.qualified_name.rsplit_once('.') else {
        return false;
    };
    if class.contains('.') || test_body_binds_local(test, fixture) {
        return false;
    }
    let Some(def) = test.fixture_defs.iter().find(|def| def.name == fixture) else {
        return false;
    };
    let rebinding = &test.constant_rebinding;
    // A writer that only runs inside a test or helper body cannot register a
    // fixture: pytest has collected the module's fixtures by then (#23798).
    let module_opaque = rebinding.unenumerable_bindings
        || (rebinding.module_opaque && !def.test_module_writes_late);
    if def.file != test.file
        && (module_opaque || rebinding.module_bound.iter().any(|name| name == fixture))
    {
        return false;
    }
    // A test decorator other than a pytest mark may swap the argument.
    def.isolated
        && test
            .decorators
            .iter()
            .all(|decorator| decorator.starts_with("pytest.mark."))
        && def.literal_construction.as_deref() == Some(class)
        && def.imports.iter().any(|import| {
            import.imported == class
                && import.alias == class
                && import_source_module_matches_owner(import, owner, &def.file)
        })
        // Any other imported name in the scope could be a fixture pytest
        // registers; only the owner's own module is trusted not to be.
        && def
            .scope_imports
            .iter()
            .all(|(file, import)| import_source_module_matches_owner(import, owner, file))
        // Last, because it parses the test: most fixtures build no instance
        // of the owner's class and are settled above (#11613).
        && injected_parameter(test, fixture)
}

/// Test-support classes whose construction with literal arguments only
/// builds an invoker: nothing they hold can carry the changed value or the
/// expected one into a test (#11016). Matched structurally, by the module the
/// fixture file imports the class from, never by fixture name.
const INERT_TOOL_CLASSES: [(&str, &str); 2] = [
    ("click.testing", "CliRunner"),
    ("typer.testing", "CliRunner"),
];

/// Whether the file's last top-level binding of `class` is an absolute
/// `from <inert tool module> import class` (no alias, no relative level: a
/// workspace-local `click/testing.py` reached through `from ..click.testing`
/// resolves to the same dotted path but is not click's runner).
fn is_inert_tool_import(statements: &[Stmt], class: &str) -> bool {
    let mut absolute = false;
    for stmt in statements {
        let Stmt::ImportFrom(import) = stmt else {
            continue;
        };
        for alias in &import.names {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name);
            if bound.as_str() != class {
                continue;
            }
            let level = import.level.as_ref().map_or(0, |level| level.to_usize());
            absolute = level == 0
                && alias.asname.is_none()
                && alias.name.as_str() == class
                && import.module.as_ref().is_some_and(|module| {
                    INERT_TOOL_CLASSES.iter().any(|(tool_module, name)| {
                        *tool_module == module.as_str() && *name == class
                    })
                });
        }
    }
    absolute
}

/// A fixture that hands the test a fresh `CliRunner()` (#11016): an isolated
/// plain fixture whose whole body is `return CliRunner(<literals>)`. The
/// runner only invokes commands, so it hides no discriminator or expected
/// value. The same test-side guards as [`literal_owner_instance_fixture`]
/// apply: a module-level pytest test that does not rebind the parameter, no
/// decorator but pytest marks, and no module binding the name over a
/// conftest fixture.
pub(super) fn inert_tool_fixture(test: &PythonTest, fixture: &str) -> bool {
    if test.framework != PythonFramework::Pytest
        || test.qualified_name != test.name
        || test_body_binds_local(test, fixture)
        || !injected_parameter(test, fixture)
    {
        return false;
    }
    let Some(def) = test.fixture_defs.iter().find(|def| def.name == fixture) else {
        return false;
    };
    let rebinding = &test.constant_rebinding;
    // A writer that only runs inside a test or helper body cannot register a
    // fixture: pytest has collected the module's fixtures by then (#23798).
    let module_opaque = rebinding.unenumerable_bindings
        || (rebinding.module_opaque && !def.test_module_writes_late);
    if def.file != test.file
        && (module_opaque || rebinding.module_bound.iter().any(|name| name == fixture))
    {
        return false;
    }
    def.isolated
        && def.inert_tool.is_some()
        && test
            .decorators
            .iter()
            .all(|decorator| decorator.starts_with("pytest.mark."))
}

#[cfg(test)]
thread_local! {
    /// Test bodies [`injected_parameter`] parsed on this thread.
    pub(super) static TEST_SIGNATURE_PARSES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Whether the test's signature takes `fixture` as a parameter pytest
/// injects: a required positional-or-keyword or keyword-only parameter. The
/// fixture argument reader skips positional-only parameters for a test as it
/// does for a fixture, and it leaves `account=FakeAccount(100)` alone, so the
/// default is what runs.
pub(super) fn injected_parameter(test: &PythonTest, fixture: &str) -> bool {
    #[cfg(test)]
    TEST_SIGNATURE_PARSES.with(|count| count.set(count.get() + 1));
    let Ok(Mod::Module(module)) = parse(&test.body_text, Mode::Module, "<python-test-signature>")
    else {
        return false;
    };
    let args = match module.body.first() {
        Some(Stmt::FunctionDef(function)) => &function.args,
        Some(Stmt::AsyncFunctionDef(function)) => &function.args,
        _ => return false,
    };
    args.args
        .iter()
        .chain(&args.kwonlyargs)
        .any(|arg| arg.def.arg.as_str() == fixture && arg.default.is_none())
}

/// Attach to every test the fixture definitions its parameters name.
pub(super) fn attach_fixture_defs(
    tests: &mut [PythonTest],
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
) {
    if defs_by_file.is_empty() {
        return;
    }
    for test in tests {
        let mut attached: Vec<PythonFixtureDef> = Vec::new();
        // A direct (non-indirect) parametrize argname is supplied by pytest,
        // not resolved as a fixture.
        for parameter in &test.fixtures {
            if test.direct_parametrized.contains(parameter) {
                continue;
            }
            // An override of `caplog` is always resolved: the log reading
            // depends on it however many other fixtures the test requests.
            if attached.len() >= MAX_FIXTURE_DEFS_PER_TEST && parameter != "caplog" {
                continue;
            }
            if let Some(def) = resolve(&test.file, parameter, defs_by_file) {
                attached.push(def.clone());
            }
        }
        for def in &mut attached {
            def.client_fixture_chain =
                client_fixture_chain(def, &test.file, defs_by_file, &test.direct_parametrized);
        }
        test.fixture_defs = attached;
    }
}

/// Whether `name` is a parameter pytest injects into the fixture whose
/// definition text is `body_text`: a required positional-or-keyword or
/// keyword-only parameter. pytest's fixture argument reader skips
/// positional-only parameters, and it leaves a defaulted parameter
/// (`def client(items_app=other)`) at its default, so neither requests a
/// fixture of that name.
pub(super) fn fixture_injects_parameter(body_text: &str, name: &str) -> bool {
    let Ok(Mod::Module(module)) = parse(body_text, Mode::Module, "<python-fixture-signature>")
    else {
        return false;
    };
    let args = match module.body.first() {
        Some(Stmt::FunctionDef(function)) => &function.args,
        Some(Stmt::AsyncFunctionDef(function)) => &function.args,
        _ => return false,
    };
    args.args
        .iter()
        .chain(&args.kwonlyargs)
        .any(|arg| arg.def.arg.as_str() == name && arg.default.is_none())
}

/// The fixture definitions a route-client fixture's application parameter
/// resolves through, in order (#14141): the client fixture's unrebound
/// parameter names another fixture, that fixture's returned name may name
/// a further fixture, and so on, capped at
/// [`super::route_client::MAX_CLIENT_FIXTURE_CHAIN`]. Dependencies resolve
/// from the requesting test's scope first (its module, then the conftest
/// chain from there), as pytest resolves a fixture dependency for the test
/// that ultimately requests it, falling back to the requesting fixture's
/// file and its conftest chain. A dependency the test directly parametrizes
/// is supplied by pytest rather than by its fixture, and a parameter with
/// a default is never injected, so either ends the chain. An unresolved,
/// cyclic or over-cap link ends the chain; the reader in
/// `related_tests.rs` then fails closed.
fn client_fixture_chain(
    start: &PythonFixtureDef,
    test_file: &Path,
    defs_by_file: &BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
    direct_parametrized: &[String],
) -> Vec<PythonFixtureDef> {
    let mut chain: Vec<PythonFixtureDef> = Vec::new();
    let mut current = start.clone();
    let mut is_client = true;
    for _ in 0..super::route_client::MAX_CLIENT_FIXTURE_CHAIN {
        // A factory-built client (`TestClient(build_app())`) names no
        // fixture parameter, so it ends the chain.
        let candidate = if is_client {
            match super::route_client::fixture_client_app_name(&current.body_text) {
                Some(super::route_client::ClientApplication::Name(name)) => Some(name),
                _ => None,
            }
        } else {
            super::route_client::fixture_returned_name(&current.body_text)
        };
        is_client = false;
        let Some(candidate) = candidate else {
            break;
        };
        if direct_parametrized.iter().any(|name| name == &candidate)
            || !fixture_injects_parameter(&current.body_text, &candidate)
            || !super::route_client::is_unrebound_parameter(&current.body_text, &candidate)
        {
            break;
        }
        let Some(next) = resolve(test_file, &candidate, defs_by_file)
            .or_else(|| resolve_from_fixture(&current.file, &candidate, defs_by_file))
        else {
            break;
        };
        if chain
            .iter()
            .any(|def: &PythonFixtureDef| def.name == next.name && def.file == next.file)
            || (next.name == start.name && next.file == start.file)
        {
            break;
        }
        let mut next = next.clone();
        next.client_fixture_chain = Vec::new();
        chain.push(next.clone());
        current = next;
    }
    chain
}

/// Resolve fixture `name` as pytest would for a fixture defined in
/// `fixture_file`: that file first, then conftests up its chain.
fn resolve_from_fixture<'a>(
    fixture_file: &Path,
    name: &str,
    defs_by_file: &'a BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
) -> Option<&'a PythonFixtureDef> {
    let find = |file: &Path| {
        defs_by_file
            .get(file)
            .and_then(|defs| defs.iter().rev().find(|def| def.name == name))
    };
    if let Some(def) = find(fixture_file) {
        return Some(def);
    }
    conftest_chain(fixture_file).find_map(|conftest| find(&conftest))
}

fn resolve<'a>(
    test_file: &Path,
    name: &str,
    defs_by_file: &'a BTreeMap<PathBuf, Vec<PythonFixtureDef>>,
) -> Option<&'a PythonFixtureDef> {
    let find = |file: &Path| {
        defs_by_file
            .get(file)
            // The last same-name definition in a file is the one pytest binds.
            .and_then(|defs| defs.iter().rev().find(|def| def.name == name))
    };
    if let Some(def) = find(test_file) {
        return Some(def);
    }
    conftest_chain(test_file).find_map(|conftest| find(&conftest))
}

/// The `conftest.py` paths pytest consults for a test file, nearest first:
/// one per directory from the file's own up to the workspace root. Shared by
/// fixture resolution and conftest-driven assertion admission (#6657).
pub(super) fn conftest_chain(test_file: &Path) -> impl Iterator<Item = PathBuf> {
    std::iter::successors(test_file.parent(), |dir| dir.parent()).map(|dir| dir.join("conftest.py"))
}

/// Withhold `extraction_complete_no_assertion` from every test whose
/// directory chain holds a conftest that can run assertion-like code around
/// it: an autouse fixture, a `pytest_runtest_*` hook, `pytest_plugins`, or a
/// conftest RIPR could not read (#6657). A recognized assertion stays
/// recognized; only a clean no-assertion state is downgraded, so a conftest
/// can never grant `NoAssertionLike`. The same conftest also ends the reading
/// that a test's calls run a module-level stand-in.
///
/// `implicit_conftests` are the workspace-relative conftest paths known to
/// install implicit setup. `is_unreadable_conftest` answers for a chain
/// conftest that is not among the implicit set: true when it exists but was
/// not read (capped, excluded or unreadable), which counts the same way.
pub(super) fn taint_admission_by_conftest(
    tests: &mut [PythonTest],
    implicit_conftests: &BTreeSet<PathBuf>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
) {
    for test in tests {
        if test.assertion_admission != PythonAssertionAdmission::NoAssertionLike
            && test.constant_rebinding.module_stand_ins.is_empty()
        {
            continue;
        }
        if conftest_chain(&test.file).any(|conftest| {
            implicit_conftests.contains(&conftest) || is_unreadable_conftest(&conftest)
        }) {
            if test.assertion_admission == PythonAssertionAdmission::NoAssertionLike {
                test.assertion_admission = PythonAssertionAdmission::Unresolved;
            }
            // Such a conftest may put the imported function back
            // (`request.module.fee = core.fee`, #21626).
            test.constant_rebinding.module_stand_ins.clear();
        }
    }
}

/// Mark every test whose directory chain holds a conftest declaring any
/// fixture or hook, or one RIPR could not read, as implicitly reachable
/// (#5491 `missing_input` fails closed by existence).
pub(super) fn mark_implicit_reach_by_conftest(
    tests: &mut [PythonTest],
    reach_conftests: &BTreeSet<PathBuf>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
) {
    for test in tests {
        if conftest_chain(&test.file).any(|conftest| {
            reach_conftests.contains(&conftest) || is_unreadable_conftest(&conftest)
        }) {
            test.constant_rebinding.implicit_reach = true;
            test.constant_rebinding.setup_reach = true;
        }
    }
}

/// A conftest that declares any fixture or hook, has top-level effects, or
/// could not be read can change what a test does without the test naming it:
/// override a built-in fixture (`def tmp_path()`, `@pytest.fixture(name=...)`),
/// append fixtures in `pytest_generate_tests`, add `filterwarnings` in
/// `pytest_configure`, or call `warnings.simplefilter("error")` at import.
/// Withhold `extraction_complete_no_assertion` from every test below such a
/// conftest (#5491). Fails closed by existence, like the implicit-reach pass,
/// and only downgrades: a conftest never grants the state.
pub(super) fn taint_admission_by_conftest_declarations(
    tests: &mut [PythonTest],
    reach_conftests: &BTreeSet<PathBuf>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
) {
    for test in tests {
        if test.assertion_admission != PythonAssertionAdmission::NoAssertionLike {
            continue;
        }
        if conftest_chain(&test.file).any(|conftest| {
            reach_conftests.contains(&conftest) || is_unreadable_conftest(&conftest)
        }) {
            test.assertion_admission = PythonAssertionAdmission::Unresolved;
        }
    }
}

/// Record, per test, the modules it imports by a bare name that exist in a
/// directory pytest puts on `sys.path` for it (#5491): the test file's own
/// directory and, while a directory is a package (`__init__.py`), each parent
/// up to and including the first directory that is not (the rootdir pytest's
/// prepend import mode inserts), and always the repository root. `is_present` answers for a
/// workspace-relative path. Single-file modules are recorded by file and
/// packages by directory; the row pass exempts only the owner's own module
/// or package.
pub(super) fn record_bare_sibling_imports(
    tests: &mut [PythonTest],
    mut is_present: impl FnMut(&Path) -> bool,
) {
    let mut resolved: BTreeMap<(PathBuf, String), Option<PathBuf>> = BTreeMap::new();
    let mut dirs_by_file: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for test in tests {
        let dirs = dirs_by_file
            .entry(test.file.clone())
            .or_insert_with(|| {
                let mut dirs = Vec::new();
                let mut dir = test.file.parent().unwrap_or(Path::new("")).to_path_buf();
                loop {
                    dirs.push(dir.clone());
                    if dir.as_os_str().is_empty() || !is_present(&dir.join("__init__.py")) {
                        break;
                    }
                    dir = dir.parent().unwrap_or(Path::new("")).to_path_buf();
                }
                // The repository root is on `sys.path` through a root
                // conftest, `python -m pytest` or an editable install, so a
                // root-level module is bare-importable too (fail-closed).
                if !dirs.iter().any(|dir| dir.as_os_str().is_empty()) {
                    dirs.push(PathBuf::new());
                }
                dirs
            })
            .clone();
        let mut found: BTreeSet<PathBuf> = BTreeSet::new();
        for import in &test.imports {
            let module = if import.source_module.is_empty() {
                import.imported.as_str()
            } else {
                import.source_module.as_str()
            };
            let Some(root) = module.split('.').next().filter(|root| !root.is_empty()) else {
                continue;
            };
            for dir in &dirs {
                let hit = resolved
                    .entry((dir.clone(), root.to_string()))
                    .or_insert_with(|| {
                        let file = dir.join(format!("{root}.py"));
                        if is_present(&file) {
                            return Some(file);
                        }
                        let package = dir.join(root);
                        is_present(&package).then_some(package)
                    })
                    .clone();
                if let Some(path) = hit {
                    found.insert(path);
                }
            }
        }
        test.bare_sibling_modules = found.into_iter().collect();
    }
}
