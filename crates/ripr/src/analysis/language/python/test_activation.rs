//! Test registration is separate from execution and failure propagation.
//!
//! Conditions and runtime rebinding are not evaluated. Recognized controls
//! therefore withhold credit even when a conditional skip might be inactive,
//! except a condition that is itself a boolean literal and so provably inert
//! (`skipif(False)`), and `importorskip` of a module every interpreter has.

use super::module_callees::own_scope_binds;
use super::module_constants::PythonModuleNames;
use super::oracles::iterates_nothing;
use super::sink_alignment::blank_quoted_strings;
use super::source_utils::{SourceText, text_for_range};
use super::{PythonFramework, PythonImport, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};

mod imported_marks;
pub(super) use imported_marks::apply_imported_marks;

pub(super) const UNRESOLVED_CASE_ID: &str = "pytest.param id not established at collection";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum DeclarationSite {
    Function,
    Class,
    Module,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonActivationControl {
    name: String,
    site: DeclarationSite,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

pub(super) fn activation_control(test: &PythonTest) -> Option<&str> {
    effective_controls(test)
        .next()
        .map(|control| control.name.as_str())
        // The body form of a conditional skip (#17881).
        .or_else(|| super::body_guard::body_guard_control(test))
}

pub(super) fn activation_control_verify_detail<'a>(
    test: &'a PythonTest,
    name: &str,
) -> Option<&'a str> {
    test.activation_controls
        .iter()
        .find(|control| control.name == name)
        .and_then(|control| control.detail.as_deref())
}

/// Whether the test carries any control its runner honours.
pub(super) fn has_activation_control(test: &PythonTest) -> bool {
    activation_control(test).is_some()
}

/// The controls the test's runner honours: a unittest-only control on a
/// pytest-style test is not one.
fn effective_controls(test: &PythonTest) -> impl Iterator<Item = &PythonActivationControl> {
    test.activation_controls
        .iter()
        .filter(|control| control.name != WRAPPING_DECORATOR)
        .filter(|control| match (control.name.as_str(), control.site) {
            ("unittest.expectedFailure", _)
            | (
                "unittest.skip" | CASE_SKIP | "unittest.skipIf" | "unittest.skipUnless",
                DeclarationSite::Class,
            ) => test.framework == PythonFramework::Unittest,
            _ => true,
        })
}

/// The control that provably keeps the test's body from running under
/// pytest and `python -m unittest`, read from source alone: an unconditional
/// `@pytest.mark.skip` or `@unittest.skip`, a module-level
/// `pytest.skip(..., allow_module_level=True)` (importing the module raises),
/// an empty parametrize table, a parametrize mark pytest refuses at
/// collection, or a later non-loop, unaliased binding that replaces an
/// undecorated (or marks-only) definition, or a coroutine or generator method
/// a plain `TestCase` calls without running. Such a test cannot fail on any
/// edit, so it is no evidence either way and a finding reached only through
/// it is a gap, the way an `#[ignore]`d Rust test is.
///
/// Every other control stays unestablished: a `skipif`/`xfail` condition is
/// not evaluated, `xfail` passes or fails by `strict` and the project's
/// `xfail_strict`, `importorskip` depends on what is installed, project-level
/// collection rules can be bypassed by naming the file, any `__test__` switch
/// can be re-enabled by a subclass or another module, and a module-site
/// `pytestmark` does not travel with a test another module imports (even one
/// with no tests of its own). A unittest-style test may run under
/// `python -m unittest`, which ignores pytest marks and parametrize, so only
/// the runner-neutral controls count for it; a class with a base outside the
/// file may be such a test ([`mark_unresolved_class_base`]); and a skip whose
/// decorator name the file rebinds ([`withhold_shadowed_skips`]) may not be
/// the runner's skip.
pub(super) fn never_runs(test: &PythonTest) -> Option<&str> {
    if test
        .activation_controls
        .iter()
        .any(|control| control.name == UNRESOLVED_CLASS_BASE)
    {
        return None;
    }
    let wrapped = has_wrapping_decorator(test);
    effective_controls(test)
        .find(|control| match (control.name.as_str(), control.site) {
            ("pytest.skip", _) => true,
            (_, DeclarationSite::Module) => false,
            (
                "unittest.skip"
                | CASE_SKIP
                | LATER_BINDING
                | UNRUN_ASYNC
                | UNRUN_ASYNC_GENERATOR
                | UNRUN_GENERATOR,
                _,
            ) => true,
            // A class `__test__ = False` is not counted: the abstract-suite
            // idiom re-enables it in a subclass (`__test__ = True`), in this
            // file or another, which collects the inherited tests.
            // A wrapper may drop the method's own marks, so a skip or empty
            // table on the function and any collection error (which may come
            // from a class/method duplicate) no longer count under one.
            ("pytest.mark.skip" | EMPTY_TABLE, site) => {
                test.framework != PythonFramework::Unittest
                    && !(wrapped && site == DeclarationSite::Function)
            }
            (COLLECTION_ERROR, _) => test.framework != PythonFramework::Unittest && !wrapped,
            _ => false,
        })
        .map(|control| control.name.as_str())
}

/// What makes a test that [`never_runs`] run, for the finding's advice.
pub(super) fn how_to_run(control: &str) -> &'static str {
    match control {
        UNRUN_ASYNC => {
            "derive the class from `unittest.IsolatedAsyncioTestCase` so the body is awaited, or add"
        }
        UNRUN_ASYNC_GENERATOR => {
            "remove the `yield` and derive the class from `unittest.IsolatedAsyncioTestCase` so the body is awaited, or add"
        }
        UNRUN_GENERATOR => "remove the `yield` so the body runs, or add",
        _ => "remove the control or add",
    }
}

/// A test class with a base this file does not define (other than
/// `object`) may be a unittest `TestCase` subclass the adapter cannot see
/// (`IsolatedAsyncioTestCase`, a Django or project base): `python -m
/// unittest` and pytest's unittest plugin then ignore pytest marks,
/// parametrize and `__test__`. The marker keeps such a test's pytest-only
/// controls unestablished; it is added only beside an existing control, so it
/// never makes an uncontrolled test controlled.
pub(super) fn mark_unresolved_class_base(test: &mut PythonTest) {
    if never_runs(test).is_some()
        && !matches!(
            never_runs(test),
            Some("unittest.skip" | CASE_SKIP | "pytest.skip" | LATER_BINDING)
        )
    {
        test.activation_controls.push(PythonActivationControl {
            name: UNRESOLVED_CLASS_BASE.to_string(),
            site: DeclarationSite::Class,
            detail: None,
        });
    }
}

const CASE_SKIP: &str = "unittest.case.skip";
const SHADOWED_SKIP: &str = "skip decorator whose name the file rebinds";

/// Downgrade a definite skip whose decorator root name (`skip`, `pytest`,
/// `unittest`, an alias) the file also binds outside an import statement, at
/// any depth of module or class blocks (`def skip(...)`, `skip = ...`, under
/// an `if`): import tracking alone would resolve it to the runner's skip.
pub(super) fn withhold_shadowed_skips(statements: &[Stmt], tests: &mut [PythonTest]) {
    #[derive(Default)]
    struct Bindings<'a> {
        names: std::collections::BTreeSet<&'a str>,
        possible_case_skip_write: bool,
    }
    // A different root can alias unittest or unittest.case. Unpacking writes
    // each target leaf, including an attribute nested in a tuple or list.
    fn may_write_case_skip(target: &Expr) -> bool {
        match target {
            Expr::Attribute(attr) => matches!(attr.attr.as_str(), "skip" | "case"),
            Expr::Tuple(tuple) => tuple.elts.iter().any(may_write_case_skip),
            Expr::List(list) => list.elts.iter().any(may_write_case_skip),
            Expr::Starred(starred) => may_write_case_skip(&starred.value),
            _ => false,
        }
    }
    fn collect<'a>(
        body: &'a [Stmt],
        out: &mut Bindings<'a>,
        skip_roots: &mut std::collections::BTreeSet<&'a str>,
    ) {
        let mut names = Vec::new();
        for stmt in body {
            // `pytest.skip = ...` patches the runner's name through an
            // attribute; its root is not the runner's either.
            let attribute_targets: Vec<&Expr> = match stmt {
                Stmt::Assign(assign) => assign.targets.iter().collect(),
                Stmt::AugAssign(assign) => vec![assign.target.as_ref()],
                Stmt::AnnAssign(assign) => vec![assign.target.as_ref()],
                _ => Vec::new(),
            };
            for target in attribute_targets {
                out.possible_case_skip_write |= may_write_case_skip(target);
                if matches!(target, Expr::Attribute(_) | Expr::Subscript(_))
                    && let Some(root) = target_root(target)
                {
                    out.names.insert(root);
                }
            }
            if let Stmt::Expr(expr) = stmt
                && let Expr::Call(call) = expr.value.as_ref()
                && call.keywords.iter().any(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_some_and(|arg| arg.as_str() == "allow_module_level")
                })
                && let Some(root) = call_root(call.func.as_ref())
            {
                skip_roots.insert(root);
            }
            if !matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)) {
                names.clear();
                names_rebound_by(stmt, &mut names);
                out.names.extend(names.iter().copied());
            }
            match stmt {
                Stmt::ClassDef(class) => collect(&class.body, out, skip_roots),
                Stmt::If(node) => {
                    collect(&node.body, out, skip_roots);
                    collect(&node.orelse, out, skip_roots);
                }
                Stmt::Try(node) => {
                    collect(&node.body, out, skip_roots);
                    collect(&node.orelse, out, skip_roots);
                    collect(&node.finalbody, out, skip_roots);
                    for handler in &node.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        collect(&handler.body, out, skip_roots);
                    }
                }
                Stmt::TryStar(node) => {
                    collect(&node.body, out, skip_roots);
                    collect(&node.orelse, out, skip_roots);
                    collect(&node.finalbody, out, skip_roots);
                    for handler in &node.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        collect(&handler.body, out, skip_roots);
                    }
                }
                Stmt::With(node) => {
                    out.possible_case_skip_write |= node
                        .items
                        .iter()
                        .filter_map(|item| item.optional_vars.as_deref())
                        .any(may_write_case_skip);
                    collect(&node.body, out, skip_roots);
                }
                Stmt::For(node) => {
                    out.possible_case_skip_write |= may_write_case_skip(&node.target);
                    collect(&node.body, out, skip_roots);
                    collect(&node.orelse, out, skip_roots);
                }
                Stmt::While(node) => {
                    collect(&node.body, out, skip_roots);
                    collect(&node.orelse, out, skip_roots);
                }
                Stmt::Match(node) => node
                    .cases
                    .iter()
                    .for_each(|case| collect(&case.body, out, skip_roots)),
                _ => {}
            }
        }
    }
    fn target_root(target: &Expr) -> Option<&str> {
        match target {
            Expr::Name(name) => Some(name.id.as_str()),
            Expr::Attribute(attribute) => target_root(attribute.value.as_ref()),
            Expr::Subscript(subscript) => target_root(subscript.value.as_ref()),
            _ => None,
        }
    }
    fn call_root(func: &Expr) -> Option<&str> {
        match func {
            Expr::Name(name) => Some(name.id.as_str()),
            Expr::Attribute(attribute) => call_root(attribute.value.as_ref()),
            _ => None,
        }
    }
    let mut bound = Bindings::default();
    let mut skip_roots = std::collections::BTreeSet::new();
    collect(statements, &mut bound, &mut skip_roots);
    if bound.names.is_empty() {
        return;
    }
    // A module-level call through a rebound root (`pytest = ...`) may not be
    // the runner's `pytest.skip`, so the import may complete.
    let module_skip_shadowed = skip_roots.iter().any(|root| bound.names.contains(root));
    for test in tests.iter_mut() {
        if module_skip_shadowed {
            for control in &mut test.activation_controls {
                if control.name == "pytest.skip" && control.site == DeclarationSite::Module {
                    control.name = SHADOWED_SKIP.to_string();
                }
            }
        }
    }
    for test in tests {
        let shadowed = test.decorators.iter().any(|decorator| {
            bound
                .names
                .contains(decorator.split(['.', '(']).next().unwrap_or(decorator))
        });
        if !shadowed && !bound.possible_case_skip_write {
            continue;
        }
        for control in &mut test.activation_controls {
            if (control.name == CASE_SKIP && (shadowed || bound.possible_case_skip_write))
                || (shadowed
                    && matches!(control.name.as_str(), "unittest.skip" | "pytest.mark.skip"))
            {
                control.name = SHADOWED_SKIP.to_string();
            }
        }
    }
}

/// Whether `name` is mentioned in `source` only by the statements of
/// `statements` that bind it: any other mention (an alias such as
/// `kept = test_x`, a decorator or call reading it, a string) may keep the
/// earlier definition alive under another collected name, so a later
/// rebinding does not prove it never runs.
pub(super) fn only_bindings_mention(source: &str, statements: &[Stmt], name: &str) -> bool {
    let is_ident = |c: char| c == '_' || crate::analysis::is_name_letter(c);
    let mentions = source
        .match_indices(name)
        .filter(|(start, _)| {
            let before = source[..*start].chars().next_back();
            let after = source[start + name.len()..].chars().next();
            !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
        })
        .count();
    mentions == binding_count(statements, name)
}

/// Whether a fixture or setup hook `body` skips on every run before the test
/// body could start (#17964): a direct statement of the body, ahead of any
/// `yield`, `return` or `raise`, and after no earlier compound statement that
/// can `return` or `yield`, that calls `pytest.skip`, `pytest.xfail` (it
/// raises, so the body never runs), `self.skipTest`
/// or `pytest.importorskip` of a module the interpreter may lack (bare,
/// bound or returned), or raises `unittest.SkipTest`. The body of a `with`
/// or `try` that cannot swallow the skip is read the same way (#21610),
/// `importorskip` aside: there the module may be installed. A name the body itself
/// takes as a parameter (`parameters`), or defines as a function that does
/// not skip, is not the runner's. `module` is the statements of the file.
pub(super) fn body_skips_unconditionally(
    body: &[Stmt],
    parameters: &[String],
    imports: &[PythonImport],
    module: &[Stmt],
) -> bool {
    body_skips_through(body, parameters, imports, module, &|_| false)
}

/// [`body_skips_unconditionally`], where a call that `helper_skips` answers for
/// skips as well (#22845).
pub(super) fn body_skips_through(
    body: &[Stmt],
    parameters: &[String],
    imports: &[PythonImport],
    module: &[Stmt],
    helper_skips: &dyn Fn(&Expr) -> bool,
) -> bool {
    let is_local = |root: &str| {
        parameters.iter().any(|parameter| parameter == root)
            || body.iter().any(|stmt| match stmt {
                Stmt::FunctionDef(function) => {
                    function.name.as_str() == root
                        && !body_skips_unconditionally(&function.body, &[], imports, module)
                }
                _ => false,
            })
    };
    let resolve = |expr: &Expr| -> Option<String> {
        let name = expr_full_name(expr)?;
        let (root, tail) = name.split_once('.').unwrap_or((name.as_str(), ""));
        if is_local(root) {
            return None;
        }
        Some(
            match imports.iter().rev().find(|import| import.alias == root) {
                Some(import) if import.source_module.is_empty() => {
                    join_tail(&import.imported, tail)
                }
                Some(import) => join_tail(
                    &format!("{}.{}", import.source_module, import.imported),
                    tail,
                ),
                None => name.clone(),
            },
        )
    };
    let skip_call = |value: &Expr| -> bool {
        if helper_skips(value) {
            return true;
        }
        let Expr::Call(call) = value else {
            return false;
        };
        match resolve(value).as_deref() {
            Some("pytest.skip" | "pytest.xfail" | "self.skipTest" | "cls.skipTest") => true,
            Some("pytest.importorskip") => !imports_present_at_test_entry(call),
            _ => false,
        }
    };
    let star = module.iter().any(|stmt| {
        matches!(stmt, Stmt::ImportFrom(import)
            if import.names.iter().any(|alias| alias.name.as_str() == "*"))
    });
    let rebound = |name: &str| own_scope_binds(body, name);
    let local =
        |name: &str| star || parameters.iter().any(|parameter| parameter == name) || rebound(name);
    let builtin = |name: &str| !local(name) && !own_scope_binds(module, name);
    let imported = |name: &str| {
        let mut binders = module
            .iter()
            .filter(|stmt| own_scope_binds(std::slice::from_ref(*stmt), name));
        !local(name)
            && matches!(
                (binders.next(), binders.next()),
                (Some(Stmt::Import(_) | Stmt::ImportFrom(_)), None)
            )
    };
    block_skips(
        body,
        &SkipReader {
            call: &skip_call,
            resolve: &resolve,
            builtin: &builtin,
            imported: &imported,
            rebound: &rebound,
        },
        false,
    ) == Some(true)
}

/// How one setup body's names and calls read.
struct SkipReader<'a> {
    /// Whether an expression is a call that always skips.
    call: &'a dyn Fn(&Expr) -> bool,
    /// The imported spelling of a name or of a call's function.
    resolve: &'a dyn Fn(&Expr) -> Option<String>,
    /// Whether a bare name still means Python's own builtin.
    builtin: &'a dyn Fn(&str) -> bool,
    /// Whether one import at the top of the file, and nothing else, binds a
    /// bare name.
    imported: &'a dyn Fn(&str) -> bool,
    /// Whether the body itself binds a bare name.
    rebound: &'a dyn Fn(&str) -> bool,
}

impl SkipReader<'_> {
    /// A skip that needs no missing module: `pytest.skip`, not
    /// `pytest.importorskip`.
    fn outright(&self, value: &Expr) -> bool {
        (self.call)(value)
            // Neither a helper that skips: it may raise something else first.
            && matches!(
                (self.resolve)(value).as_deref(),
                Some("pytest.skip" | "pytest.xfail" | "self.skipTest" | "cls.skipTest")
            )
            && self.names_the_runner(value)
    }

    /// Whether the root of the skip's name is the import at the top of the file,
    /// or a `self` the body does not rebind.
    fn names_the_runner(&self, skip: &Expr) -> bool {
        expr_full_name(skip).is_some_and(|name| {
            let root = name.split('.').next().unwrap_or_default();
            (self.imported)(root) || (matches!(root, "self" | "cls") && !(self.rebound)(root))
        })
    }

    fn raises_skip(&self, raised: &Expr) -> bool {
        matches!(
            (self.resolve)(raised).as_deref(),
            Some("unittest.SkipTest" | "unittest.case.SkipTest")
        )
    }

    /// A statement that skips and, its arguments being literals, can raise
    /// nothing else first.
    fn plain_skip(&self, stmt: &Stmt) -> bool {
        let literal = |value: &Expr| match value {
            Expr::Call(call) => {
                call.args
                    .iter()
                    .all(|argument| matches!(argument, Expr::Constant(_)))
                    // `skip("x", nope=1)` raises a `TypeError` instead.
                    && call.args.len() + call.keywords.len() <= 1
                    && call.keywords.iter().all(|keyword| {
                        keyword.arg.as_deref() == Some("reason")
                            && matches!(keyword.value, Expr::Constant(_))
                    })
            }
            value => matches!(value, Expr::Name(_) | Expr::Attribute(_)),
        };
        match stmt {
            Stmt::Expr(expr) => self.outright(&expr.value) && literal(&expr.value),
            Stmt::Raise(raise) => raise.exc.as_deref().is_some_and(|raised| {
                self.raises_skip(raised) && self.names_the_runner(raised) && literal(raised)
            }),
            _ => false,
        }
    }
}

/// Whether running `block` always skips (`Some(true)`), may hand control to
/// the test first (`Some(false)`), or does neither. `nested` is a block of a
/// `with` or `try`, where only an outright skip counts.
fn block_skips(block: &[Stmt], reader: &SkipReader<'_>, nested: bool) -> Option<bool> {
    let skips = |value: &Expr| {
        if nested {
            reader.outright(value)
        } else {
            (reader.call)(value)
        }
    };
    for stmt in block {
        if matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        ) {
            continue;
        }
        // Read before the skip itself: `pytest.skip((yield 1))` yields first.
        if yields(stmt) {
            return Some(false);
        }
        match stmt {
            Stmt::Expr(expr) => {
                let skipped = match expr.value.as_ref() {
                    Expr::NamedExpr(named) => reader.outright(&named.value),
                    value => skips(value),
                };
                if skipped {
                    return Some(true);
                }
            }
            Stmt::Assign(assign) => {
                if skips(assign.value.as_ref()) {
                    return Some(true);
                }
            }
            Stmt::AnnAssign(assign) => {
                if assign
                    .value
                    .as_deref()
                    .is_some_and(|value| reader.outright(value))
                {
                    return Some(true);
                }
            }
            Stmt::Return(statement) => {
                return Some(statement.value.as_deref().is_some_and(skips));
            }
            Stmt::Raise(statement) => {
                return Some(statement.exc.as_deref().is_some_and(|raised| {
                    reader.raises_skip(raised) && (!nested || reader.names_the_runner(raised))
                }));
            }
            compound => {
                if region_skips(compound, reader) {
                    return Some(true);
                }
                // #17964 review: a compound statement that can return or yield
                // may hand control to the test before a later skip, so the
                // skip is conditional on that branch not being taken. A
                // `raise` there errors the test instead, so the test body
                // still never runs.
                if super::admission::nested_blocks(compound)
                    .into_iter()
                    .any(block_may_leave)
                {
                    return Some(false);
                }
            }
        }
    }
    None
}

/// Whether a `with` or `try` always skips and lets the skip out (#21610).
/// `suppress`, `pytest.raises` or a manager of the project may swallow it, as
/// may a handler, so both are read from closed lists.
fn region_skips(stmt: &Stmt, reader: &SkipReader<'_>) -> bool {
    let transparent = |items: &[ast::WithItem]| {
        items.iter().all(|item| {
            matches!(item.context_expr, Expr::Call(_))
                && (reader.resolve)(&item.context_expr).is_some_and(|name| {
                    TRANSPARENT_MANAGERS.contains(&name.as_str())
                        && if name == "open" {
                            (reader.builtin)("open")
                        } else {
                            // The name must mean the import, not a double.
                            expr_full_name(&item.context_expr).is_some_and(|spelled| {
                                (reader.imported)(spelled.split('.').next().unwrap_or_default())
                            })
                        }
                })
        })
    };
    match stmt {
        Stmt::With(with) => {
            transparent(&with.items) && block_skips(&with.body, reader, true) == Some(true)
        }
        Stmt::Try(attempt) => {
            // Anything run ahead of the skip, its own arguments included, can
            // raise into a handler, which then goes on to the test.
            let skips = if attempt.handlers.is_empty() {
                block_skips(&attempt.body, reader, true) == Some(true)
            } else {
                attempt
                    .body
                    .first()
                    .is_some_and(|stmt| reader.plain_skip(stmt))
            };
            attempt.handlers.iter().all(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                let kinds = match handler.type_.as_deref() {
                    Some(Expr::Tuple(tuple)) => tuple.elts.as_slice(),
                    Some(kind) => std::slice::from_ref(kind),
                    None => return false,
                };
                kinds.iter().all(|kind| {
                    matches!(kind, Expr::Name(name) if ORDINARY_EXCEPTIONS
                        .contains(&name.id.as_str())
                        && (reader.builtin)(name.id.as_str()))
                })
            }) && skips
                && !block_may_leave(&attempt.finalbody)
        }
        _ => false,
    }
}

/// Standard context managers that let an exception of their body out.
const TRANSPARENT_MANAGERS: [&str; 8] = [
    "contextlib.nullcontext",
    "contextlib.closing",
    "contextlib.redirect_stdout",
    "contextlib.redirect_stderr",
    "open",
    "tempfile.NamedTemporaryFile",
    "tempfile.TemporaryDirectory",
    "warnings.catch_warnings",
];

/// Builtin exceptions that catch neither pytest's `Skipped`, a
/// `BaseException`, nor `unittest.SkipTest`, a direct `Exception`.
const ORDINARY_EXCEPTIONS: [&str; 14] = [
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "ConnectionError",
    "FileNotFoundError",
    "ImportError",
    "IndexError",
    "KeyError",
    "LookupError",
    "ModuleNotFoundError",
    "NotImplementedError",
    "OSError",
    "TypeError",
    "ValueError",
];

/// Whether a nested block can hand control to the test: a `return` or
/// `yield` anywhere inside it, outside nested definitions. A `raise` cannot:
/// a raising fixture or setup hook errors the test before its body runs.
fn block_may_leave(block: &[Stmt]) -> bool {
    block.iter().any(|stmt| match stmt {
        Stmt::Return(_) => true,
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => false,
        other => {
            yields(other)
                || super::admission::nested_blocks(other)
                    .into_iter()
                    .any(block_may_leave)
        }
    })
}

/// Whether an expression `stmt` itself holds contains a `yield` or
/// `yield from`, wherever it sits (`x: int = yield 1`, `print((yield 1))`,
/// `if (yield):`, `case _ if (yield):`). An `await` hands control to the event loop, not to the
/// test, so an async fixture that awaits and then skips still skips every run.
fn yields(stmt: &Stmt) -> bool {
    let is_yield = |expr: &Expr| matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_));
    let mut found = false;
    super::module_constants::visit_statement_exprs(stmt, &mut |expr| {
        found |= is_yield(expr);
    });
    // The shared walk reads a `match` subject, not its case guards.
    if let Stmt::Match(statement) = stmt {
        for guard in statement
            .cases
            .iter()
            .filter_map(|case| case.guard.as_ref())
        {
            super::module_constants::walk_expr(guard, &mut |expr| found |= is_yield(expr));
        }
    }
    found
}

/// How many statements of `statements` may bind `name` (a superset).
pub(super) fn binding_count(statements: &[Stmt], name: &str) -> usize {
    let mut names = Vec::new();
    statements
        .iter()
        .filter(|stmt| {
            names.clear();
            names_rebound_by(stmt, &mut names);
            names.contains(&name)
        })
        .count()
}

const EMPTY_TABLE: &str = "pytest.mark.parametrize(empty table)";
const COLLECTION_ERROR: &str = "pytest.mark.parametrize(collection error)";
/// A test method whose class never awaits or iterates what it returns
/// (`plain_case_bases/unrun_bodies.rs`, #21844).
pub(super) const UNRUN_ASYNC: &str = "async test method in unittest.TestCase";
pub(super) const UNRUN_ASYNC_GENERATOR: &str =
    "async test method with a yield in unittest.TestCase";
pub(super) const UNRUN_GENERATOR: &str = "yield in a test method of unittest.TestCase";
const LATER_BINDING: &str = "later binding of the test name";
/// A later `for` target rebinding: the loop may bind nothing, so the earlier
/// definition may survive and run.
const LATER_LOOP_BINDING: &str = "later loop binding of the test name";
const TEST_SWITCH_OFF: &str = "pytest.collection(__test__ = False)";
const TEST_SWITCH_UNRESOLVED: &str = "pytest.collection(__test__ unresolved)";
/// Marks a test whose class may be a hidden unittest `TestCase`; see
/// [`mark_unresolved_class_base`].
const UNRESOLVED_CLASS_BASE: &str = "test class with a base outside this file";
/// A test inherited from another module whose classes may change how it runs
/// (`mixin_run_hooks.rs`).
const INHERITED_RUN_UNREAD: &str = "inherited test whose class may change how it runs";
/// A class that defines the assertion, `fail` or `run` its test depends on
/// without provably handing it on (`replaced_checks.rs`).
const REPLACED_CHECK: &str = "test class that replaces the check or run method";
/// Marks a test whose own decorators include one that is neither a pytest
/// mark nor a unittest decorator; see [`with_wrapping_decorator_marker`].
const WRAPPING_DECORATOR: &str = "test decorator that may replace the marked function";

/// A wrapper may run a different body even when the runner collects the test.
pub(super) fn has_wrapping_decorator(test: &PythonTest) -> bool {
    test.activation_controls
        .iter()
        .any(|control| control.name == WRAPPING_DECORATOR)
}

/// An unknown decorator may return a different function or class.
/// Resolve aliases at the declaration, before test-body imports.
pub(super) fn decorators_may_wrap(decorators: &[Expr], imports: &[PythonImport]) -> bool {
    decorators.iter().any(|decorator| {
        !expr_full_name(decorator).is_some_and(|name| {
            let (root, tail) = name.split_once('.').unwrap_or((name.as_str(), ""));
            let resolved = match imports.iter().rev().find(|import| import.alias == root) {
                Some(import) if import.source_module.is_empty() => {
                    join_tail(&import.imported, tail)
                }
                Some(import) => join_tail(
                    &format!("{}.{}", import.source_module, import.imported),
                    tail,
                ),
                None => name.clone(),
            };
            resolved.starts_with("pytest.mark.") || resolved.starts_with("unittest.")
        })
    })
}

/// Add [`WRAPPING_DECORATOR`] beside a test's own controls when one of its
/// decorators is not a pytest mark or unittest decorator (or cannot be read).
/// Pytest keeps a mark on the decorated function object, so such a decorator
/// may return a fresh callable without the mark that pytest collects and runs
/// (`@wrap` over `@pytest.mark.skip`). `unittest.skip` replaces the body
/// itself, so it still never runs. The marker is not itself a control: it
/// is left out of [`effective_controls`], so it never makes an uncontrolled
/// test controlled. It is added even without a function-site control because
/// a class/method parametrize duplicate may later add a collection error
/// from the method's own (possibly discarded) mark.
pub(super) fn with_wrapping_decorator_marker(
    decorators: &[Expr],
    imports: &[PythonImport],
    mut controls: Vec<PythonActivationControl>,
) -> Vec<PythonActivationControl> {
    if decorators_may_wrap(decorators, imports) {
        controls.push(PythonActivationControl {
            name: WRAPPING_DECORATOR.to_string(),
            site: DeclarationSite::Function,
            detail: None,
        });
    }
    controls
}

/// A bare decorator can return a fresh callable without the assertion
/// (#17963). The runner still collects and runs that callable, so keep the
/// ordinary activation limit rather than declaring a skipped test.
pub(super) fn apply_local_stub_decorators(
    statements: &[Stmt],
    names: &super::module_constants::PythonModuleNames<'_>,
    tests: &mut [PythonTest],
) {
    if tests.is_empty() {
        return;
    }
    let mut decorators = std::collections::BTreeSet::new();
    let mut replaced = std::collections::BTreeSet::new();
    for stmt in statements {
        let Stmt::FunctionDef(def) = stmt else {
            continue;
        };
        let name = def.name.as_str();
        if returns_inert_stub(def) && names.holds(name) {
            decorators.insert(name);
        } else if let [Expr::Name(decorator)] = def.decorator_list.as_slice()
            && decorators.contains(decorator.id.as_str())
            && names.holds(name)
        {
            replaced.insert(name);
        }
    }
    for test in tests {
        if replaced.contains(test.qualified_name.as_str()) {
            test.activation_controls.push(PythonActivationControl {
                name: "local decorator returning a no-op function".to_string(),
                site: DeclarationSite::Function,
                detail: None,
            });
        }
    }
}

fn returns_inert_stub(def: &ast::StmtFunctionDef) -> bool {
    let [Stmt::FunctionDef(stub), Stmt::Return(ret)] = def.body.as_slice() else {
        return false;
    };
    if !matches!(ret.value.as_deref(), Some(Expr::Name(name)) if name.id == stub.name) {
        return false;
    }
    // In particular, a default argument or annotation on the nested def
    // could itself call the original test while applying the decorator.
    let plain = |function: &ast::StmtFunctionDef| {
        function.decorator_list.is_empty()
            && function.type_params.is_empty()
            && function.returns.is_none()
            && function.args.posonlyargs.is_empty()
            && function.args.kwonlyargs.is_empty()
            && function.args.vararg.is_none()
            && function.args.kwarg.is_none()
    };
    let [arg] = def.args.args.as_slice() else {
        return false;
    };
    if !plain(def)
        || arg.default.is_some()
        || arg.def.annotation.is_some()
        || !plain(stub)
        || !stub.args.args.is_empty()
    {
        return false;
    }
    match stub.body.as_slice() {
        [Stmt::Pass(_)] => true,
        [Stmt::Return(ret)] => ret.value.as_deref().is_none_or(
            |value| matches!(value, Expr::Constant(c) if matches!(c.value, ast::Constant::None)),
        ),
        _ => false,
    }
}

pub(super) fn activation_controls(
    decorators: &[Expr],
    definition_imports: &[PythonImport],
    site: DeclarationSite,
) -> Vec<PythonActivationControl> {
    decorators
        .iter()
        .filter_map(|decorator| {
            let name = resolve_control(&expr_full_name(decorator)?, definition_imports)?;
            (!condition_is_inert(&name, decorator)).then_some(name)
        })
        .map(|name| PythonActivationControl {
            name,
            site,
            detail: None,
        })
        .collect()
}

/// A skip or xfail whose condition is a boolean literal that never triggers it:
/// `skipif(False, reason=...)`, `skipIf(False, ...)`, `skipUnless(True, ...)`,
/// `xfail(False, reason=...)`. Only the literal counts; a name, a comparison or
/// a string condition is evaluated at collection time and stays a control.
///
/// The call must also be one the runner accepts: pytest rejects a boolean
/// condition without a string `reason=`, ORs every positional condition and lets
/// `condition=` override them, and `unittest.skipIf` raises without its `reason`.
/// Any other shape keeps the control rather than guess what the runner does.
fn condition_is_inert(resolved: &str, decorator: &Expr) -> bool {
    let (inert_value, unittest_style) = match resolved {
        "pytest.mark.skipif" | "pytest.mark.xfail" => (false, false),
        "unittest.skipIf" => (false, true),
        "unittest.skipUnless" => (true, true),
        _ => return false,
    };
    let Expr::Call(call) = decorator else {
        return false;
    };
    if has_starred(&call.args) || call.keywords.iter().any(|keyword| keyword.arg.is_none()) {
        return false;
    }
    let keyword = |name: &str| {
        call.keywords
            .iter()
            .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name))
            .map(|keyword| &keyword.value)
    };
    let positional = |index: usize| call.args.get(index);
    // `skipIf(condition, reason)` takes both positionally; pytest marks take
    // the condition alone and the reason only as a keyword.
    let max_positional = if unittest_style { 2 } else { 1 };
    if call.args.len() > max_positional {
        return false;
    }
    let condition = match (positional(0), keyword("condition")) {
        (Some(value), None) | (None, Some(value)) => value,
        _ => return false,
    };
    let reason = match (
        unittest_style.then(|| positional(1)).flatten(),
        keyword("reason"),
    ) {
        (Some(value), None) | (None, Some(value)) => value,
        _ => return false,
    };
    let is_string = matches!(
        reason,
        Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_))
    );
    is_string
        && matches!(
            condition,
            Expr::Constant(constant)
                if matches!(constant.value, ast::Constant::Bool(value) if value == inert_value)
        )
}

fn has_starred(args: &[Expr]) -> bool {
    args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
}

pub(super) fn resolve_control(decorator: &str, imports: &[PythonImport]) -> Option<String> {
    let (root, tail) = decorator.split_once('.').unwrap_or((decorator, ""));
    // Avoid resolving ordinary fixture/parametrization metadata at every query.
    if !tail.is_empty()
        && !matches!(
            tail.rsplit('.').next(),
            Some("skip" | "skipIf" | "skipUnless" | "expectedFailure" | "skipif" | "xfail")
        )
    {
        return None;
    }
    let Some(import) = imports.iter().rev().find(|import| import.alias == root) else {
        // Unresolved canonical spellings retain conservative unestablished
        // activation; an explicit different import must never be bypassed.
        if decorator == CASE_SKIP {
            return Some("unresolved unittest.case.skip".to_string());
        }
        return is_control_name(decorator).then(|| decorator.to_string());
    };
    let mut resolved = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    if !tail.is_empty() {
        resolved.push('.');
        resolved.push_str(tail);
    }
    (is_control_name(&resolved) || resolved == CASE_SKIP).then_some(resolved)
}

fn is_control_name(name: &str) -> bool {
    matches!(
        name,
        "unittest.skip"
            | "unittest.skipIf"
            | "unittest.skipUnless"
            | "unittest.expectedFailure"
            | "pytest.mark.skip"
            | "pytest.mark.skipif"
            | "pytest.mark.xfail"
    )
}

/// How a class or module body binds the `__test__` collection switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TestSwitch {
    /// No binding: pytest collects by its usual name rules.
    Unset,
    /// Bound to the literal `True`, which keeps (or restores) collection.
    Enabled,
    /// A direct top-level binding to the literal `False`: pytest never
    /// collects the scope.
    Off,
    /// Bound to anything not provably `True` or `False` (a name, a call, an
    /// augmented, destructured or deleted binding, a binding under a branch):
    /// pytest may skip the scope, so credit stays withheld.
    Disabled,
}

fn is_test_switch(target: &Expr) -> bool {
    matches!(target, Expr::Name(name) if name.id.as_str() == "__test__")
}

/// Whether `target` binds `__test__` directly or inside a tuple, list or
/// starred destructuring target.
fn target_binds_test_switch(target: &Expr) -> bool {
    match target {
        Expr::Tuple(tuple) => tuple.elts.iter().any(target_binds_test_switch),
        Expr::List(list) => list.elts.iter().any(target_binds_test_switch),
        Expr::Starred(starred) => target_binds_test_switch(starred.value.as_ref()),
        other => is_test_switch(other),
    }
}

fn is_literal_true(value: &Expr) -> bool {
    matches!(
        value,
        Expr::Constant(constant) if matches!(constant.value, ast::Constant::Bool(true))
    )
}

fn is_literal_false(value: &Expr) -> bool {
    matches!(
        value,
        Expr::Constant(constant) if matches!(constant.value, ast::Constant::Bool(false))
    )
}

/// The switch a direct binding of `value` sets.
fn literal_switch(value: &Expr) -> TestSwitch {
    if is_literal_true(value) {
        TestSwitch::Enabled
    } else if is_literal_false(value) {
        TestSwitch::Off
    } else {
        TestSwitch::Disabled
    }
}

/// The `__test__` binding of a class or module `body`. A top-level binding
/// follows normal rebinding order; any `__test__` binding nested under a
/// compound statement is not evaluated, so it counts as `Disabled`.
pub(super) fn test_switch(body: &[Stmt]) -> TestSwitch {
    let mut switch = TestSwitch::Unset;
    for stmt in body {
        match stmt {
            Stmt::Assign(assign) if assign.targets.iter().any(target_binds_test_switch) => {
                // A destructured binding (`(__test__, x) = (False, 1)`) is not
                // evaluated, so it counts as Disabled even for a `True` value.
                switch = if assign.targets.iter().any(is_test_switch) {
                    literal_switch(assign.value.as_ref())
                } else {
                    TestSwitch::Disabled
                };
            }
            // A bare annotation (`__test__: bool`) creates no attribute.
            Stmt::AnnAssign(assign)
                if is_test_switch(assign.target.as_ref()) && assign.value.is_some() =>
            {
                switch = assign
                    .value
                    .as_deref()
                    .map_or(TestSwitch::Disabled, literal_switch);
            }
            Stmt::AugAssign(assign) if is_test_switch(assign.target.as_ref()) => {
                switch = TestSwitch::Disabled;
            }
            Stmt::Delete(delete) if delete.targets.iter().any(is_test_switch) => {
                switch = TestSwitch::Disabled;
            }
            Stmt::If(_)
            | Stmt::Try(_)
            | Stmt::TryStar(_)
            | Stmt::With(_)
            | Stmt::For(_)
            | Stmt::While(_)
            | Stmt::Match(_)
                if nested_binds_test_switch(stmt) =>
            {
                switch = TestSwitch::Disabled;
            }
            _ => {}
        }
    }
    switch
}

fn nested_binds_test_switch(stmt: &Stmt) -> bool {
    let mut blocks: Vec<&[Stmt]> = Vec::new();
    match stmt {
        Stmt::If(node) => blocks.extend([node.body.as_slice(), node.orelse.as_slice()]),
        Stmt::Try(node) => {
            blocks.extend([
                node.body.as_slice(),
                node.orelse.as_slice(),
                node.finalbody.as_slice(),
            ]);
            for handler in &node.handlers {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                blocks.push(handler.body.as_slice());
            }
        }
        Stmt::TryStar(node) => {
            blocks.extend([
                node.body.as_slice(),
                node.orelse.as_slice(),
                node.finalbody.as_slice(),
            ]);
            for handler in &node.handlers {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                blocks.push(handler.body.as_slice());
            }
        }
        Stmt::With(node) => blocks.push(node.body.as_slice()),
        Stmt::For(node) => blocks.extend([node.body.as_slice(), node.orelse.as_slice()]),
        Stmt::While(node) => blocks.extend([node.body.as_slice(), node.orelse.as_slice()]),
        Stmt::Match(node) => blocks.extend(node.cases.iter().map(|case| case.body.as_slice())),
        _ => {}
    }
    blocks
        .into_iter()
        .any(|block| test_switch(block) != TestSwitch::Unset)
}

/// A literal `False` switch is `Off` only when every `__test__` mention in
/// the module is a direct binding statement of a module or class body; any
/// other mention (`Cls.__test__ = True`, `setattr(..., "__test__", ...)`,
/// `cls.__test__` in `__init_subclass__` or a decorator) may re-enable it at
/// runtime, so the switch is unresolved.
pub(super) fn settle_switch(switch: TestSwitch, source: &str) -> TestSwitch {
    if switch == TestSwitch::Off && !test_switch_mentions_are_bindings(source) {
        TestSwitch::Disabled
    } else {
        switch
    }
}

/// Every `__test__` in `source` starts a line that binds it directly
/// (`__test__ = ...` or `__test__: T = ...`). Any other mention, including
/// one in a string or comment, fails closed.
fn test_switch_mentions_are_bindings(source: &str) -> bool {
    let bindings = source
        .lines()
        .filter(|line| {
            line.trim_start()
                .strip_prefix("__test__")
                .is_some_and(|rest| {
                    let rest = rest.trim_start();
                    (rest.starts_with('=') && !rest.starts_with("==")) || rest.starts_with(':')
                })
        })
        .count();
    source.matches("__test__").count() == bindings
}

/// The control a class or module `__test__` binding that is not provably
/// `True` applies: a literal `False` is pytest's own opt-out, so no test
/// below it is collected; any other binding may opt out.
pub(super) fn test_switch_control(
    switch: TestSwitch,
    site: DeclarationSite,
) -> Option<PythonActivationControl> {
    match switch {
        TestSwitch::Unset | TestSwitch::Enabled => None,
        TestSwitch::Off => Some(collection_control(TEST_SWITCH_OFF, site)),
        TestSwitch::Disabled => Some(collection_control(TEST_SWITCH_UNRESOLVED, site)),
    }
}

/// A control for a test pytest's collection rules do not select (project
/// configuration, `conftest.py` ignores, `__test__`).
pub(super) fn collection_control(name: &str, site: DeclarationSite) -> PythonActivationControl {
    PythonActivationControl {
        name: name.to_string(),
        site,
        detail: None,
    }
}

pub(super) fn collection_control_with_detail(
    name: &str,
    site: DeclarationSite,
    detail: String,
) -> PythonActivationControl {
    PythonActivationControl {
        name: name.to_string(),
        site,
        detail: Some(detail),
    }
}

/// A parametrize decorator over an empty literal table collects the test as
/// skipped, so its body never runs (#9691).
pub(super) fn empty_parametrize_control(decorators: &[Expr]) -> Option<PythonActivationControl> {
    decorators.iter().find_map(|decorator| {
        let Expr::Call(call) = decorator else {
            return None;
        };
        if !expr_full_name(call.func.as_ref()).is_some_and(|name| {
            matches!(
                name.as_str(),
                "pytest.mark.parametrize" | "mark.parametrize"
            )
        }) {
            return None;
        }
        let values = call.args.get(1).or_else(|| {
            call.keywords
                .iter()
                .find(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_some_and(|arg| arg.as_str() == "argvalues")
                })
                .map(|keyword| &keyword.value)
        })?;
        let empty = match values {
            Expr::List(list) => list.elts.is_empty(),
            Expr::Tuple(tuple) => tuple.elts.is_empty(),
            _ => false,
        };
        empty.then(|| PythonActivationControl {
            name: EMPTY_TABLE.to_string(),
            site: DeclarationSite::Function,
            detail: None,
        })
    })
}

/// Every row of a pytest parametrize table carries an unconditional
/// `pytest.mark.skip`: pytest reports each case skipped and the body never
/// runs, as under a `pytest.mark.skip` on the test (#17845 follow-up).
pub(super) fn every_row_skipped_control() -> PythonActivationControl {
    PythonActivationControl {
        name: "pytest.mark.skip".to_string(),
        site: DeclarationSite::Function,
        detail: None,
    }
}

/// A parametrize mark pytest refuses at collection (`indirect=None`, an
/// unknown `indirect` name, an argname parametrized twice): the test is
/// reported as a collection error and its body never runs (#10867).
pub(super) fn parametrize_collection_error_control(
    site: DeclarationSite,
) -> PythonActivationControl {
    PythonActivationControl {
        name: COLLECTION_ERROR.to_string(),
        site,
        detail: None,
    }
}

/// A later binding of the same name in the same scope replaced this test
/// definition before collection, so pytest and unittest never run its body.
///
/// `in_loop_only` marks a rebinding that only a `for` target makes: the loop
/// may bind nothing, so the control stays unestablished.
pub(super) fn shadowed_by_later_binding_control(
    site: DeclarationSite,
    in_loop_only: bool,
) -> PythonActivationControl {
    PythonActivationControl {
        name: if in_loop_only {
            LATER_LOOP_BINDING
        } else {
            LATER_BINDING
        }
        .to_string(),
        site,
        detail: None,
    }
}

/// Whether a statement after `index` in the same list rebinds `name` without
/// reading the earlier definition (a wrapper such as `name = mark(name)` keeps
/// it running).
#[cfg(test)]
pub(super) fn rebound_later(
    statements: &[Stmt],
    index: usize,
    name: &str,
    source: &SourceText<'_>,
) -> bool {
    statements[index + 1..]
        .iter()
        .any(|stmt| rebinds(stmt, name, source))
}

/// Where each name could be rebound in one statement list, so asking whether a
/// later statement rebinds a definition's name looks at the statements that
/// bind that name instead of every statement after it (a module of N tests
/// otherwise costs N scans of up to N statements).
pub(super) struct LaterBindings<'a> {
    positions: std::collections::HashMap<&'a str, Vec<usize>>,
}

impl<'a> LaterBindings<'a> {
    pub(super) fn of(statements: &'a [Stmt]) -> Self {
        let mut positions: std::collections::HashMap<&'a str, Vec<usize>> =
            std::collections::HashMap::new();
        let mut names = Vec::new();
        for (index, stmt) in statements.iter().enumerate() {
            names.clear();
            names_rebound_by(stmt, &mut names);
            for name in &names {
                positions.entry(name).or_default().push(index);
            }
        }
        Self { positions }
    }

    /// Whether a statement after `index` other than a `for` loop rebinds
    /// `name`: a definite rebinding, since a loop may bind nothing.
    pub(super) fn rebound_later_outside_loops(
        &self,
        statements: &[Stmt],
        index: usize,
        name: &str,
        source: &SourceText<'_>,
    ) -> bool {
        self.positions.get(name).is_some_and(|positions| {
            let first = positions.partition_point(|&position| position <= index);
            positions[first..].iter().any(|&position| {
                let stmt = &statements[position];
                !matches!(stmt, Stmt::For(_) | Stmt::AsyncFor(_)) && rebinds(stmt, name, source)
            })
        })
    }

    /// [`rebound_later`] over the same list `of` indexed.
    pub(super) fn rebound_later(
        &self,
        statements: &[Stmt],
        index: usize,
        name: &str,
        source: &SourceText<'_>,
    ) -> bool {
        let found = self.positions.get(name).is_some_and(|positions| {
            let first = positions.partition_point(|&position| position <= index);
            positions[first..]
                .iter()
                .any(|&position| rebinds(&statements[position], name, source))
        });
        // The tests run every answer against the scan over all later statements
        // (up to a size, so a test build stays linear on a large generated file).
        #[cfg(test)]
        assert!(
            statements.len() > 512 || found == rebound_later(statements, index, name, source),
            "indexed rebinding lookup disagrees with the full scan for {name}"
        );
        found
    }
}

/// Every name `stmt` could rebind in [`rebinds`]; a superset, since `rebinds`
/// also checks what the binding reads.
pub(super) fn names_rebound_by<'a>(stmt: &'a Stmt, out: &mut Vec<&'a str>) {
    fn target<'a>(expr: &'a Expr, out: &mut Vec<&'a str>) {
        match expr {
            Expr::Name(bound) => out.push(bound.id.as_str()),
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| target(elt, out)),
            Expr::List(list) => list.elts.iter().for_each(|elt| target(elt, out)),
            Expr::Starred(starred) => target(starred.value.as_ref(), out),
            _ => {}
        }
    }
    match stmt {
        Stmt::FunctionDef(def) => out.push(def.name.as_str()),
        Stmt::AsyncFunctionDef(def) => out.push(def.name.as_str()),
        Stmt::ClassDef(def) => out.push(def.name.as_str()),
        Stmt::Assign(assign) => assign.targets.iter().for_each(|t| target(t, out)),
        Stmt::AnnAssign(assign) => target(assign.target.as_ref(), out),
        Stmt::Delete(delete) => delete.targets.iter().for_each(|t| target(t, out)),
        Stmt::For(for_stmt) => target(for_stmt.target.as_ref(), out),
        Stmt::With(with) => with
            .items
            .iter()
            .filter_map(|item| item.optional_vars.as_deref())
            .for_each(|var| target(var, out)),
        Stmt::Import(import) => {
            out.extend(import.names.iter().filter_map(|alias| match &alias.asname {
                Some(asname) => Some(asname.as_str()),
                None => alias.name.as_str().split('.').next(),
            }))
        }
        Stmt::ImportFrom(import) => out.extend(
            import
                .names
                .iter()
                .map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str()),
        ),
        _ => {}
    }
}

/// Whether `stmt` rebinds `name` without reading the earlier definition.
fn rebinds(stmt: &Stmt, name: &str, source: &SourceText<'_>) -> bool {
    // Quoted text (`factory('test_p')`) is not a read of the earlier definition.
    let reads_name =
        |range| mentions_identifier(&blank_quoted_strings(&text_for_range(source, range)), name);
    let targets_name = |target: &Expr| binds_name(target, name);
    match stmt {
        Stmt::FunctionDef(def) => {
            def.name.as_str() == name && !def.decorator_list.iter().any(|d| reads_name(d.range()))
        }
        Stmt::AsyncFunctionDef(def) => {
            def.name.as_str() == name && !def.decorator_list.iter().any(|d| reads_name(d.range()))
        }
        Stmt::ClassDef(def) => {
            def.name.as_str() == name
                && !def.decorator_list.iter().any(|d| reads_name(d.range()))
                && !def.bases.iter().any(|b| reads_name(b.range()))
        }
        Stmt::Assign(assign) => {
            assign.targets.iter().any(targets_name) && !reads_name(assign.value.range())
        }
        Stmt::AnnAssign(assign) => {
            targets_name(assign.target.as_ref())
                && assign
                    .value
                    .as_ref()
                    .is_some_and(|value| !reads_name(value.range()))
        }
        // `del name` unbinds the earlier definition before collection.
        Stmt::Delete(delete) => delete.targets.iter().any(targets_name),
        // A loop or `with` target rebinds the name to a value that is not the
        // earlier definition (the iterable or context manager could read it,
        // so those stay credited).
        // An empty literal iterable never binds the target, so the earlier
        // definition survives.
        Stmt::For(for_stmt) => {
            targets_name(for_stmt.target.as_ref())
                && !reads_name(for_stmt.iter.range())
                && !iterates_nothing(for_stmt.iter.as_ref())
        }
        Stmt::With(with) => with.items.iter().any(|item| {
            item.optional_vars.as_deref().is_some_and(targets_name)
                && !reads_name(item.context_expr.range())
        }),
        // `import name` / `import name.sub` (binds the root) / `import x as
        // name` / `from m import name [as alias]` rebind the name in this scope.
        Stmt::Import(import) => import.names.iter().any(|alias| match &alias.asname {
            Some(asname) => asname.as_str() == name,
            None => alias.name.as_str().split('.').next() == Some(name),
        }),
        Stmt::ImportFrom(import) => import
            .names
            .iter()
            .any(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name),
        _ => false,
    }
}

/// Whether `target` binds `name` directly or inside a tuple/list target.
fn binds_name(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Name(bound) => bound.id.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| binds_name(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| binds_name(elt, name)),
        Expr::Starred(starred) => binds_name(starred.value.as_ref(), name),
        _ => false,
    }
}

/// Whether `name` occurs in `text` as a whole identifier, so `test_p_helper`
/// or `xtest_p` does not count as a read of `test_p`.
fn mentions_identifier(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c == '_' || crate::analysis::is_name_letter(c);
    text.match_indices(name).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// Whether `controls` hold [`parametrize_collection_error_control`].
pub(super) fn has_collection_error(controls: &[PythonActivationControl]) -> bool {
    controls
        .iter()
        .any(|control| control.name == COLLECTION_ERROR)
}

/// Module-level controls skip every test in the file: `pytest.importorskip`,
/// `pytest.skip(..., allow_module_level=True)` and a `pytestmark` that applies
/// a recognized skip or xfail mark. A skip on optional import failure is
/// conditional, like importorskip, and cannot prove the module never runs.
pub(super) fn apply_module_controls(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    names: &PythonModuleNames<'_>,
    unresolved_case_id: bool,
    tests: &mut [PythonTest],
) {
    apply_body_importorskip(source, statements, imports, tests);
    let controls = module_controls(source, statements, imports, names, unresolved_case_id);
    apply_named_mark_controls(source, statements, imports, tests);
    if controls.is_empty() {
        return;
    }
    for test in tests {
        test.activation_controls.extend(controls.iter().cloned());
    }
}

/// The module-level controls [`apply_module_controls`] gives every test of
/// the module; also read for a class whose inherited tests are written in
/// another module (`imported_mixins.rs`).
pub(super) fn module_controls(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    names: &PythonModuleNames<'_>,
    unresolved_case_id: bool,
) -> Vec<PythonActivationControl> {
    let mut controls: Vec<PythonActivationControl> = statements
        .iter()
        .flat_map(|stmt| module_statement_controls(stmt, imports, names))
        .collect();
    if unresolved_case_id {
        controls.push(PythonActivationControl {
            name: UNRESOLVED_CASE_ID.to_string(),
            site: DeclarationSite::Module,
            detail: None,
        });
    }
    controls.extend(test_switch_control(
        settle_switch(test_switch(statements), source),
        DeclarationSite::Module,
    ));
    let aliases = mark_aliases(statements, imports);
    controls.extend(
        statements
            .iter()
            .filter_map(pytestmark_marks)
            .flatten()
            .filter_map(|mark| aliased_mark_control(mark, &aliases))
            .map(|name| PythonActivationControl {
                name,
                site: DeclarationSite::Module,
                detail: None,
            }),
    );
    controls
}

/// A direct optional import at the start of a test can prevent every
/// assertion from running. A call after an assertion or inside a branch
/// cannot justify marking the entire test. Only use an imported pytest
/// callable whose name and attribute have no competing binding.
fn apply_body_importorskip(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    if !source.contains("importorskip") || tests.is_empty() {
        return;
    }
    let text = SourceText::new(source);
    let mut controls = std::collections::BTreeMap::new();
    for statement in statements {
        let body = match statement {
            Stmt::FunctionDef(f) => &f.body,
            Stmt::AsyncFunctionDef(f) => &f.body,
            _ => continue,
        };
        let first = body.iter().find(|statement| {
            let Stmt::Expr(expression) = statement else {
                return true;
            };
            !matches!(
                expression.value.as_ref(),
                Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Str(_),
                    ..
                })
            )
        });
        let value = match first {
            Some(Stmt::Expr(e)) => &e.value,
            Some(Stmt::Assign(a)) => &a.value,
            _ => continue,
        };
        let Expr::Call(call) = value.as_ref() else {
            continue;
        };
        let (name, direct) = match call.func.as_ref() {
            Expr::Name(n) => (n.id.as_str(), true),
            Expr::Attribute(a) if a.attr.as_str() == "importorskip" => {
                let Expr::Name(n) = a.value.as_ref() else {
                    continue;
                };
                (n.id.as_str(), false)
            }
            _ => continue,
        };
        let mut bindings = imports.iter().filter(|i| i.alias == name);
        if let Some(binding) = bindings.next()
            && bindings.next().is_none()
            && !imports_present_at_test_entry(call)
            && if direct {
                binding.source_module == "pytest" && binding.imported == "importorskip"
            } else {
                binding.source_module.is_empty() && binding.imported == "pytest"
            }
        {
            controls.insert(text.line_for_offset(usize::from(statement.start())), name);
        }
    }
    for test in tests {
        if let Some(name) = controls.get(&test.line)
            && !test.constant_rebinding.rebinds(name)
            && !test.constant_rebinding.assigns_attribute("importorskip")
            && !test.fixtures.iter().any(|f| f.as_str() == *name)
        {
            test.activation_controls.push(PythonActivationControl {
                name: "pytest.importorskip".into(),
                site: DeclarationSite::Function,
                detail: None,
            });
        }
    }
}

/// Module-level names bound once to a skip, skipif or xfail mark
/// (`requires_backend = pytest.mark.skipif(not HAS_BACKEND, reason="...")`,
/// `slow = unittest.skip("slow")`), with the control each stands for. A name
/// the module may bind twice, or a mark whose literal condition never
/// triggers, is not one.
pub(super) fn mark_aliases(statements: &[Stmt], imports: &[PythonImport]) -> Vec<(String, String)> {
    statements
        .iter()
        .filter_map(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return None;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return None;
            };
            let name = target.id.as_str();
            if name == "pytestmark" {
                return None;
            }
            // The mark is read first: counting bindings walks the module, so
            // it runs only for the few names bound to a mark.
            let control = direct_mark_control(assign.value.as_ref(), imports)?;
            (binding_count(statements, name) == 1).then(|| (name.to_string(), control))
        })
        .collect()
}

fn direct_mark_control(mark: &Expr, imports: &[PythonImport]) -> Option<String> {
    let control = resolve_control(&expr_full_name(mark)?, imports)?;
    (!condition_is_inert(&control, mark)).then_some(control)
}

fn aliased_mark_control(mark: &Expr, aliases: &[(String, String)]) -> Option<String> {
    let Expr::Name(name) = mark else {
        return None;
    };
    aliases
        .iter()
        .find(|(alias, _)| alias == name.id.as_str())
        .map(|(_, control)| control.clone())
}

/// The marks a `pytestmark = ...` statement lists, when `stmt` is one.
fn pytestmark_marks(stmt: &Stmt) -> Option<Vec<&Expr>> {
    let Stmt::Assign(assign) = stmt else {
        return None;
    };
    assign
        .targets
        .iter()
        .any(|target| matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark"))
        .then(|| match assign.value.as_ref() {
            Expr::List(list) => list.elts.iter().collect(),
            Expr::Tuple(tuple) => tuple.elts.iter().collect(),
            other => vec![other],
        })
}

fn function_decorators(stmt: &Stmt) -> Option<(String, &[Expr])> {
    match stmt {
        Stmt::FunctionDef(function) => Some((
            function.name.to_string(),
            function.decorator_list.as_slice(),
        )),
        Stmt::AsyncFunctionDef(function) => Some((
            function.name.to_string(),
            function.decorator_list.as_slice(),
        )),
        _ => None,
    }
}

/// The control an inherited test takes when `mixin_run_hooks.rs` cannot rule
/// out that a class it runs through keeps its assertions from the runner.
pub(super) fn inherited_run_control() -> PythonActivationControl {
    PythonActivationControl {
        name: INHERITED_RUN_UNREAD.to_string(),
        site: DeclarationSite::Class,
        detail: None,
    }
}

/// The control a test takes when `replaced_checks.rs` cannot show that its
/// class's own assertion or run method still reports a failure.
pub(super) fn replaced_check_control() -> PythonActivationControl {
    PythonActivationControl {
        name: REPLACED_CHECK.to_string(),
        site: DeclarationSite::Class,
        detail: None,
    }
}

/// The skip marks a class puts on every test it collects through a
/// module-level alias (`@requires_backend`) or a class-body `pytestmark`.
pub(super) fn class_mark_controls(
    class: &ast::StmtClassDef,
    imports: &[PythonImport],
    aliases: &[(String, String)],
) -> Vec<PythonActivationControl> {
    class
        .decorator_list
        .iter()
        .filter_map(|decorator| aliased_mark_control(decorator, aliases))
        .chain(
            class
                .body
                .iter()
                .filter_map(pytestmark_marks)
                .flatten()
                .filter_map(|mark| {
                    direct_mark_control(mark, imports)
                        .or_else(|| aliased_mark_control(mark, aliases))
                }),
        )
        .map(|name| PythonActivationControl {
            name,
            site: DeclarationSite::Class,
            detail: None,
        })
        .collect()
}

/// A class-body mark reads local names before module names. Do not
/// propagate a mark through a shadowed name or a replaced pytestmark.
fn class_marks_are_stable(
    class: &ast::StmtClassDef,
    bindings: &super::module_constants::ModuleBindingFacts,
) -> bool {
    if !bindings.bound_once(class.name.as_str()) || bindings.may_assign_attribute("pytestmark") {
        return false;
    }
    let Some(locals) = super::module_constants::class_scope_names(&class.body) else {
        return false;
    };
    let stable = |mark: &Expr| {
        expr_full_name(mark).is_some_and(|name| {
            let root = name.split('.').next().unwrap_or_default();
            bindings.bound_once(root) && !locals.iter().any(|local| local == root)
        })
    };
    locals.iter().filter(|name| *name == "pytestmark").count() <= 1
        && class.decorator_list.iter().all(stable)
        && class
            .body
            .iter()
            .filter_map(pytestmark_marks)
            .flatten()
            .all(stable)
}

/// #17963: a skip mark reached through a module-level name, and a class-body
/// `pytestmark`, control the tests they apply to the way the inline spelling
/// does. `@requires_backend` on a test or its class, `pytestmark = alias` (or
/// a list holding it) at module level, and `pytestmark = <mark or alias>` in
/// a class body are read. Only top-level definitions and the methods of
/// top-level classes are followed. Class marks accumulate along stable,
/// plain-name bases in this module, including through non-test mixins.
fn apply_named_mark_controls(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    let aliases = mark_aliases(statements, imports);
    // A base expression reads the binding at the class definition. Publish
    // only earlier, unambiguous classes, never an imported or rebound name.
    let bindings = std::cell::LazyCell::new(|| {
        super::module_constants::ModuleBindingFacts::of(source, statements)
    });
    let mut inherited = std::collections::BTreeMap::<&str, Vec<PythonActivationControl>>::new();
    let aliased = |decorators: &[Expr], site: DeclarationSite| -> Vec<PythonActivationControl> {
        decorators
            .iter()
            .filter_map(|decorator| aliased_mark_control(decorator, &aliases))
            .map(|name| PythonActivationControl {
                name,
                site,
                detail: None,
            })
            .collect()
    };
    let mut extend = |matches: &dyn Fn(&str) -> bool, controls: Vec<PythonActivationControl>| {
        if controls.is_empty() {
            return;
        }
        for test in tests.iter_mut() {
            if matches(test.qualified_name.as_str()) {
                test.activation_controls.extend(controls.iter().cloned());
            }
        }
    };
    for stmt in statements {
        if let Some((name, decorators)) = function_decorators(stmt) {
            extend(
                &|qualified| qualified == name,
                aliased(decorators, DeclarationSite::Function),
            );
        } else if let Stmt::ClassDef(class) = stmt {
            let prefix = format!("{}.", class.name);
            for member in &class.body {
                if let Some((name, decorators)) = function_decorators(member) {
                    let qualified_name = format!("{prefix}{name}");
                    extend(
                        &|qualified| qualified == qualified_name,
                        aliased(decorators, DeclarationSite::Function),
                    );
                }
            }
            let mut class_controls = class_mark_controls(class, imports, &aliases);
            // Pytest collects marks from each base even if a subclass has
            // its own pytestmark. Diamond inheritance contributes each
            // control only once. Inline class decorators already follow
            // the class hierarchy during collection.
            for base in &class.bases {
                if let Expr::Name(base) = base
                    && let Some(marks) = inherited.get(base.id.as_str())
                {
                    for mark in marks {
                        if !class_controls.contains(mark) {
                            class_controls.push(mark.clone());
                        }
                    }
                }
            }
            if !class_controls.is_empty() && class_marks_are_stable(class, &bindings) {
                let marks = class_controls
                    .iter()
                    .filter(|mark| mark.name.starts_with("pytest.mark."))
                    .cloned()
                    .collect();
                inherited.insert(class.name.as_str(), marks);
            }
            extend(&|qualified| qualified.starts_with(&prefix), class_controls);
        }
    }
}

/// The module-level control a bare or bound call statement applies.
fn module_call_controls(value: &Expr, imports: &[PythonImport]) -> Vec<PythonActivationControl> {
    let Expr::Call(call) = value else {
        return Vec::new();
    };
    let Some(name) = expr_full_name(call.func.as_ref()) else {
        return Vec::new();
    };
    let (root, tail) = name.split_once('.').unwrap_or((name.as_str(), ""));
    let resolved = match imports.iter().rev().find(|import| import.alias == root) {
        Some(import) if import.source_module.is_empty() => join_tail(&import.imported, tail),
        Some(import) => join_tail(
            &format!("{}.{}", import.source_module, import.imported),
            tail,
        ),
        None => name.clone(),
    };
    let module_skip = match resolved.as_str() {
        "pytest.importorskip" => !imports_always_present_module(call),
        "pytest.skip" => call.keywords.iter().any(|keyword| {
            keyword
                .arg
                .as_ref()
                .is_some_and(|arg| arg.as_str() == "allow_module_level")
        }),
        _ => false,
    };
    if module_skip {
        vec![PythonActivationControl {
            name: resolved,
            site: DeclarationSite::Module,
            detail: None,
        }]
    } else {
        Vec::new()
    }
}

/// A plain optional import with a direct skip in its ImportError handler
/// has the same uncertainty as pytest.importorskip. Do not feed the bare
/// "pytest.skip" control to never_runs: the dependency may be installed.
fn skips_on_missing_import(
    node: &ast::StmtTry,
    imports: &[PythonImport],
    names: &PythonModuleNames<'_>,
) -> bool {
    let optional = match node.body.as_slice() {
        [Stmt::Import(import)] => import.names.iter().any(|alias| {
            let name = alias.name.as_str();
            name != "pytest" && !ALWAYS_PRESENT_MODULES.contains(&name)
        }),
        // A name may be absent even in an installed module.
        [Stmt::ImportFrom(_)] => true,
        _ => false,
    };
    let [ast::ExceptHandler::ExceptHandler(handler)] = node.handlers.as_slice() else {
        return false;
    };
    if !optional
        || !matches!(handler.type_.as_deref(), Some(Expr::Name(name))
            if matches!(name.id.as_str(), "ImportError" | "ModuleNotFoundError") && !names.binds(name.id.as_str()))
    {
        return false;
    }
    let Some(Stmt::Expr(statement)) = handler.body.first() else {
        return false;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return false;
    };
    if !call.keywords.iter().any(|kw| {
        kw.arg
            .as_ref()
            .is_some_and(|name| name.as_str() == "allow_module_level")
            && is_literal_true(&kw.value)
    }) {
        return false;
    }
    let (root, direct) = match call.func.as_ref() {
        Expr::Name(name) => (name.id.as_str(), true),
        Expr::Attribute(attr) if attr.attr.as_str() == "skip" => {
            let Expr::Name(name) = attr.value.as_ref() else {
                return false;
            };
            (name.id.as_str(), false)
        }
        _ => return false,
    };
    if !names.holds(root) {
        return false;
    }
    let mut bindings = imports.iter().filter(|import| import.alias == root);
    bindings.next().is_some_and(|binding| {
        if direct {
            binding.source_module == "pytest" && binding.imported == "skip"
        } else {
            binding.source_module.is_empty() && binding.imported == "pytest"
        }
    }) && bindings.next().is_none()
}

fn module_statement_controls(
    stmt: &Stmt,
    imports: &[PythonImport],
    names: &PythonModuleNames<'_>,
) -> Vec<PythonActivationControl> {
    match stmt {
        Stmt::Try(node) if skips_on_missing_import(node, imports, names) => {
            vec![PythonActivationControl {
                name: "pytest.skip on optional import failure".into(),
                site: DeclarationSite::Module,
                detail: None,
            }]
        }
        Stmt::Expr(expr) => module_call_controls(expr.value.as_ref(), imports),
        Stmt::Assign(assign) => {
            let is_pytestmark = assign.targets.iter().any(
                |target| matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark"),
            );
            if !is_pytestmark {
                // `np = pytest.importorskip("numpy")` skips the module the same way.
                return module_call_controls(assign.value.as_ref(), imports);
            }
            let marks: Vec<&Expr> = match assign.value.as_ref() {
                Expr::List(list) => list.elts.iter().collect(),
                Expr::Tuple(tuple) => tuple.elts.iter().collect(),
                other => vec![other],
            };
            let marks: Vec<Expr> = marks.into_iter().cloned().collect();
            activation_controls(&marks, imports, DeclarationSite::Module)
        }
        _ => Vec::new(),
    }
}

/// Running this test already required pytest. A literal reason changes only
/// the skip message. A version requirement can still skip an installed module.
fn imports_present_at_test_entry(call: &ast::ExprCall) -> bool {
    let harmless_keywords = match call.keywords.as_slice() {
        [] => true,
        [keyword] => {
            keyword
                .arg
                .as_ref()
                .is_some_and(|arg| arg.as_str() == "reason")
                && matches!(&keyword.value, Expr::Constant(c) if matches!(c.value, ast::Constant::Str(_)))
        }
        _ => false,
    };
    harmless_keywords
        && matches!(call.args.as_slice(), [Expr::Constant(c)]
        if matches!(&c.value, ast::Constant::Str(name) if name == "pytest" || ALWAYS_PRESENT_MODULES.contains(&name.as_str())))
}

/// Modules every supported interpreter ships, so `importorskip` of one never
/// skips. Any other argument, a `minversion` or a `reason` keeps the control.
const ALWAYS_PRESENT_MODULES: &[&str] = &[
    "abc",
    "collections",
    "contextlib",
    "copy",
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
    "pathlib",
    "random",
    "re",
    "statistics",
    "string",
    "sys",
    "textwrap",
    "time",
    "typing",
    "uuid",
];

fn imports_always_present_module(call: &ast::ExprCall) -> bool {
    call.keywords.is_empty()
        && call.args.len() == 1
        && matches!(
            call.args.first(),
            Some(Expr::Constant(constant))
                if matches!(&constant.value, ast::Constant::Str(name)
                    if ALWAYS_PRESENT_MODULES.contains(&name.as_str()))
        )
}

fn join_tail(base: &str, tail: &str) -> String {
    if tail.is_empty() {
        base.to_string()
    } else {
        format!("{base}.{tail}")
    }
}

#[cfg(test)]
mod later_bindings_tests;
