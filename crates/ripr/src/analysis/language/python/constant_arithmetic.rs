//! A one-line edit whose only change is a numeric literal inside an
//! arithmetic expression over the owner's parameters (#16973).
//!
//! `return round(days / 30.5)` to `return round(days / 30.4)` gives a
//! different result only for a `days` the two divisors round differently:
//! `137` is one, `31` and `61` are not. A strong exact-value assertion whose
//! every call passes a value both versions map to the same result passes
//! before and after the edit, so reach plus a strong oracle does not
//! discriminate it.
//!
//! The rule reads one line shape: `return <expr>` or `<name> = <expr>`,
//! where the old and new expressions have the same supported shape except
//! one or more `int` or `float` literals or comparison operators (`0 <= n <
//! 10` to `0 <= n <= 10`, #22036), and `<expr>` uses only literals,
//! owner parameters the body never rebinds, arithmetic, comparisons,
//! conditional expressions, the unshadowed builtins `bool` and `round`, the
//! latter with one argument or a bounded non-negative digit count, and one plain f-string replacement
//! field. Each strong related call (`boundary.rs`) must bind every parameter
//! the expression names to a literal or pure integer constant; both versions
//! are evaluated with the module-value evaluator (`module_value.rs`), and
//! every call must give the same value of the same type, a float bit for
//! bit. A plain numeric interpolation is compared by that type and value
//! rather than by approximating Python's float rendering. Anything the
//! evaluator does not model, a raise included, leaves the verdict to the
//! other rules.
//!
//! An assignment is read as well as a `return`: the parameters are stable,
//! so the assigned name holds the same value under both versions wherever
//! the line runs, and everything after it computes the same.
//!
//! When every name the expression reads is instead bound to a constant by
//! the straight-line statements before it (`x = 0`), the line computes one
//! value on every call; an edit both versions evaluate alike there changes
//! no behavior and emits no probe (`changed_expression_is_equivalent`,
//! #17255).

use super::arm_activation::builtin_names_intact;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::strong_owner_call_values;
use super::call_variant::PythonCallVariantEvidence;
use super::module_callees::calls_own_name;
use super::module_value::names_stdlib_module;
use super::module_value::{Scope, Value, evaluate};
use super::no_behavior::call_arglists_with_offsets;
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, cross_module_callers_exceed_cap,
    helper_caller_walk_incomplete, helper_owner_call_candidates,
    import_source_module_matches_owner, owner_import_modules_for, owner_module_callees,
};
use super::source_utils::SourceText;
use super::{PythonOwner, PythonTest};
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex, parse};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The largest non-negative integer the discriminator search tries.
const EXAMPLE_SEARCH_LIMIT: i128 = 10_000;

/// Evidence that every strong related call binds the changed expression's
/// parameters to values both versions evaluate alike, or None.
pub(super) fn python_constant_arithmetic_evidence(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.term_facts.calls_own_name()
    {
        // A recursive call can pass the expression a value no test call
        // spells.
        return None;
    }
    let Some((old_expr, new_expr, old_text, new_text)) = changed_expression(old_line, new_line)
    else {
        return added_lower_on_param_compare_evidence(
            old_line,
            new_line,
            line,
            owner,
            owner_source,
            related_candidates,
            focus,
        )
        .or_else(|| {
            // The string twin: a changed string literal in a method chain over
            // one parameter (#17798).
            super::string_transform::python_string_transform_evidence(
                old_line,
                new_line,
                line,
                owner,
                owner_source,
                related_candidates,
                focus,
            )
        });
    };
    let names_one_edge = match (&old_expr, &new_expr) {
        (Expr::Compare(old), Expr::Compare(new)) => {
            old.ops != new.ops && super::boundary::python_return_comparison(new_line).is_some()
        }
        (Expr::IfExp(old), Expr::IfExp(new)) => matches!(
            (old.test.as_ref(), new.test.as_ref()),
            (Expr::Compare(old), Expr::Compare(new)) if old.ops != new.ops && new.ops.len() == 1
        ),
        _ => false,
    };
    if names_one_edge {
        // `return n < 10` to `return n <= 10`, or `a if n < 10 else b`: the
        // boundary reading names the one edge itself.
        return None;
    }
    let mut params = Vec::new();
    if !readable(&old_expr, &mut params) || !readable(&new_expr, &mut params) {
        return None;
    }
    params.sort();
    params.dedup();
    if params.is_empty() {
        // A literal-only expression differs on every input.
        return None;
    }
    for param in &params {
        if !owner
            .parameters
            .iter()
            .any(|parameter| &parameter.name == param)
            || !owner.term_facts.is_stable_parameter(param)
        {
            return None;
        }
    }
    if calls_builtin(&old_expr) || calls_builtin(&new_expr) {
        // A bare `round` or `bool` is the builtin only when nothing in the
        // owner's file rebinds the name.
        if !owner_source
            .is_some_and(|source| builtin_names_intact(owner, source, &["round", "bool"]))
        {
            return None;
        }
    }
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    for row in &rows {
        let bindings: Vec<(String, Value)> = params
            .iter()
            .map(|param| Some((param.clone(), literal(row.values.get(param)?)?)))
            .collect::<Option<_>>()?;
        if !same_value(
            &run_for_comparison(&old_expr, &bindings)?,
            &run_for_comparison(&new_expr, &bindings)?,
        ) {
            return None;
        }
    }
    // A named input is a repair target only when every call runs the line:
    // under `if x == 0:` the expressions differ at `1`, but `scale(1)` never
    // reaches them (#16973 review).
    let example = match params.as_slice() {
        [param] if owner_source.is_some_and(|source| runs_on_every_call(source, owner, line)) => {
            first_difference(&old_expr, &new_expr, param)
        }
        _ => None,
    };
    let names = params
        .iter()
        .map(|param| format!("`{param}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Some(PythonCallVariantEvidence {
        discriminator: format!(
            "{names} with a value that `{old_text}` and `{new_text}` evaluate differently{}",
            match example {
                Some(example) => format!(", such as `{example}`"),
                None => String::new(),
            }
        ),
        old_call: old_text,
        new_call: new_text,
    })
}

/// Parameters by name, each with the value a call gives it.
type Inputs = [(String, Value)];

/// The value of the old and of the new version.
type BothValues = Option<(Value, Value)>;

/// What the owner returns on the old and the new version for one input, when
/// every call runs the edited `return` of such an expression and nothing else
/// gives its parameters a value.
pub(super) fn returned_values<'a>(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &'a PythonOwner,
    owner_source: Option<&str>,
) -> Option<impl Fn(&Inputs) -> BothValues + 'a> {
    let (target, ..) = statement_expression(new_line)?;
    let (old, new, ..) = changed_expression(old_line, new_line)?;
    let mut names = Vec::new();
    if target.is_some()
        || owner.owner_kind != Some(OwnerKind::Function)
        || !owner.decorators.is_empty()
        || !readable(&old, &mut names)
        || !readable(&new, &mut names)
        || !names
            .iter()
            .all(|name| owner.term_facts.is_stable_parameter(name))
        || !owner_source.is_some_and(|source| {
            runs_on_every_call(source, owner, line)
                && builtin_names_intact(owner, source, &["round"])
        })
    {
        return None;
    }
    Some(move |given: &[(String, Value)]| {
        let bindings: Vec<(String, Value)> = names
            .iter()
            .map(|name| {
                let value = given
                    .iter()
                    .find(|(known, _)| known == name)
                    .map(|(_, value)| value.clone())
                    .or_else(|| {
                        let parameter = owner.parameters.iter().find(|it| &it.name == name)?;
                        literal(parameter.default.as_deref()?)
                    })?;
                Some((name.clone(), value))
            })
            .collect::<Option<_>>()?;
        Some((run(&old, &bindings)?, run(&new, &bindings)?))
    })
}

/// Whether `line` starts a statement of the owner's own body that every
/// call reaches; see [`straight_prefix`].
pub(super) fn runs_on_every_call(source: &str, owner: &PythonOwner, line: usize) -> bool {
    straight_prefix(source, owner, line).is_some()
}

/// The body of `statement` when it defines the function `name`.
fn body_of<'a>(statement: &'a Stmt, name: &str) -> Option<&'a [Stmt]> {
    match statement {
        Stmt::FunctionDef(function) if function.name.as_str() == name => Some(&function.body),
        Stmt::AsyncFunctionDef(function) if function.name.as_str() == name => Some(&function.body),
        _ => None,
    }
}

/// The constants bound to plain names before `line`, in order, when `line`
/// starts a statement of the owner's own body that every call reaches: each
/// statement before it is `pass`, a bare constant (a docstring) or a
/// constant bound to plain names, so no earlier branch, loop, `return`,
/// `raise` or raising expression (`1 / (x - 1)`, a call, an attribute store)
/// can leave first, and the line is not nested in a block. None otherwise.
fn straight_prefix(source: &str, owner: &PythonOwner, line: usize) -> Option<Vec<(String, Expr)>> {
    let module = super::module_parse::parse_module_shared(Path::new("<owner>"), source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let text = SourceText::new(source);
    let bodies: Vec<&[Stmt]> = module
        .body
        .iter()
        .flat_map(|statement| match statement {
            Stmt::ClassDef(class) => class
                .body
                .iter()
                .filter_map(|item| body_of(item, &owner.name))
                .collect(),
            _ => body_of(statement, &owner.name)
                .into_iter()
                .collect::<Vec<_>>(),
        })
        .collect();
    let constant = |value: &Expr| matches!(value, Expr::Constant(_));
    let plain_name = |target: &Expr| match target {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    };
    bodies.iter().find_map(|body| {
        let mut bound = Vec::new();
        for statement in *body {
            if text.line_for_offset(usize::from(ast::Ranged::range(statement).start())) == line {
                return Some(bound);
            }
            match statement {
                Stmt::Assign(assign) if constant(&assign.value) => {
                    for target in &assign.targets {
                        bound.push((plain_name(target)?, (*assign.value).clone()));
                    }
                }
                Stmt::AnnAssign(assign) => {
                    let name = plain_name(&assign.target)?;
                    match assign.value.as_deref() {
                        // `a: int` binds nothing.
                        None => {}
                        Some(value) if constant(value) => bound.push((name, value.clone())),
                        Some(_) => return None,
                    }
                }
                Stmt::Pass(_) => {}
                Stmt::Expr(expr) if constant(&expr.value) => {}
                _ => return None,
            }
        }
        None
    })
}

/// Whether a changed numeric literal cannot change what the line computes on
/// any call (#17255): every name the expression reads is bound to a constant
/// by the straight-line statements before it (`x = 0` before
/// `return x * 2` changed to `return x * 3`), and both versions evaluate to
/// the same value of the same type, a float bit for bit. Such an edit has no
/// behavior delta, so no test could notice it and no input can be named.
/// The values come from the new file; a diff that also changes one of those
/// bindings carries that change on the binding's own line.
pub(super) fn changed_expression_is_equivalent(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &PythonOwner,
    owner_source: Option<&str>,
) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return false;
    }
    let Some((old_expr, new_expr, _, _)) = changed_expression(old_line, new_line) else {
        return false;
    };
    let mut names = Vec::new();
    if !readable(&old_expr, &mut names) || !readable(&new_expr, &mut names) || names.is_empty() {
        return false;
    }
    names.sort();
    names.dedup();
    if (calls_builtin(&old_expr) || calls_builtin(&new_expr))
        && !builtin_names_intact(owner, source, &["round", "bool"])
    {
        return false;
    }
    let Some(prefix) = straight_prefix(source, owner, line) else {
        return false;
    };
    let Some(bindings) = names
        .iter()
        .map(|name| {
            let (_, value) = prefix.iter().rev().find(|(bound, _)| bound == name)?;
            Some((name.clone(), run(value, &[])?))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    match (
        run_for_comparison(&old_expr, &bindings),
        run_for_comparison(&new_expr, &bindings),
    ) {
        (Some(old), Some(new)) => same_value(&old, &new),
        _ => false,
    }
}

/// Builtins a test body may call without the call reaching the owner.
const INERT_BUILTINS: [&str; 22] = [
    "abs",
    "all",
    "any",
    "bool",
    "dict",
    "float",
    "frozenset",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "print",
    "range",
    "repr",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
];

/// The run's owners and tests, for the caller scan.
pub(super) type RunOwnersAndTests<'a> = (&'a [PythonOwner], &'a [PythonTest]);

/// Whether every way a test can reach the owner is a direct call the row
/// reader enumerates (#16973 review). The rows (`boundary.rs`) read only
/// direct owner calls; a test that also reaches the owner through a helper
/// (`twice(137)` with `def twice(d): return 2 * months(d)`), passes it as a
/// value (`map(months, [137])`, `partial(months, ...)`), or calls any other
/// function or method may pass it a separating input no row shows. Such a
/// test keeps the other rules' verdict, so the gate never names a missing
/// input a test already supplies.
///
/// - Every related test, and every other test in a related test's file,
///   holds only direct calls of the owner (`months(...)`, or
///   `obj.<owner>(...)` for a method), calls of a few builtins that take no
///   callable here, `self.assert*(...)` and `pytest.*(...)`; no `lambda`, no
///   user fixture or value helper, no other mention of the owner's name, and
///   no relation the reader reaches through another callable.
/// - The owner's own module names neither the owner nor any other function
///   of the run outside a function body, so no import-time call computes a
///   value a test imports.
/// - No function of the owner's module that the owner calls, directly or
///   through other functions of that module, calls the owner back
///   (`owner_called_back`), so the owner does not re-enter itself with an
///   input the rows do not show (#19538).
/// - Those files import only the owner's module, under the imported names
///   or a spelling of the owner the row reader resolves (`import src.lib`,
///   `from src.lib import months as m`), the standard library and pytest,
///   with no sibling test-support module,
///   and run no code outside the test function that could reach the owner
///   (`implicit_reach`: a setup hook, an autouse fixture, a module-level
///   call, a fixture-declaring `conftest.py`).
/// - The code of those files outside their test functions (module scope,
///   class bodies, `setUp`, helpers) names neither the owner nor any other
///   function of the run (`outside_test_names`).
/// - No test that can run anywhere in the run calls a source caller of the
///   owner, same module or one cross-module hop
///   (`helper_owner_call_candidates`; a test that `never_runs` shows cannot
///   run passes no input and is not counted), and
///   that walk followed every caller: one a bound left unfollowed may have a
///   test of its own (`helper_caller_walk_incomplete`,
///   `cross_module_callers_exceed_cap`, #18927).
///
/// Not seen: a test in another file that reaches the owner only through a
/// helper defined in a test-support module beyond those hops, a function of
/// another module that the owner calls and that calls the owner back, and a
/// call through a dynamically fetched module (`sys.modules[__name__]`).
pub(super) fn owner_paths_enumerated(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> bool {
    paths_enumerated(owner, owner_source, related_candidates, run, None, None)
}

/// [`owner_paths_enumerated`] for a method, when the caller has run its class, which a
/// test builds the object from, and seen that building it calls nothing.
pub(super) fn method_paths_enumerated(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> bool {
    let built = Some(owner.class_path.as_str());
    paths_enumerated(owner, owner_source, related_candidates, run, None, built)
}

/// [`owner_paths_enumerated`] for a caller that reads the calls of every
/// related test (#21846). It accepts two more shapes in a test, and looks in
/// one more place:
///
/// - the callable-form `raises` (`pytest.raises(TypeError, months, "a")`),
///   whose call the rows hold;
/// - a call of another function, a class or a method of the owner's module that
///   cannot lead back to the owner (`ModuleReach`), so a file may test several
///   functions and a test may build the object it calls (#22099); one that can
///   is refused as a value too (`apply(cap, 9)`);
/// - no test of another file binds the owner, its module or a name of it that
///   may lead to the owner, or imports a module that leads to it
///   (`unread_test_may_reach_owner`).
pub(super) fn owner_calls_all_read(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> bool {
    let Some(reach) = owner_source.and_then(|source| {
        ModuleReach::of(source, owner, |module| {
            // A project's own `parser.py` hides the standard one.
            run.0.iter().any(|other| {
                other.file.iter().any(|part| {
                    Path::new(part).file_stem().and_then(|stem| stem.to_str()) == Some(module)
                })
            })
        })
    }) else {
        return false;
    };
    paths_enumerated(
        owner,
        owner_source,
        related_candidates,
        run,
        Some(&reach),
        None,
    ) && !super::related_tests::unread_test_may_reach_owner(
        owner,
        run.0,
        run.1,
        |name| reach.reaching.contains(name),
        |file| {
            related_candidates
                .iter()
                .any(|candidate| candidate.test.file == file)
        },
    )
}

/// Whether the rows of a reader of direct calls hold every input that reaches
/// the owner. A class in the owner's module, or a test of another function in
/// the test's file, is no way to the owner by itself. The callable form of
/// `raises` is one such a reader does not see.
pub(super) fn rows_show_every_call(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> bool {
    owner_paths_enumerated(owner, owner_source, related_candidates, run)
        || !owner.used_otherwise
            && owner_calls_all_read(owner, owner_source, related_candidates, run)
}

fn paths_enumerated(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    (owners, all_tests): RunOwnersAndTests<'_>,
    reach: Option<&ModuleReach>,
    built: Option<&str>,
) -> bool {
    let method = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    // A test may hand an object to code that calls the method (#22099).
    if method && reach.is_some() {
        return false;
    }
    // The owner's own module runs code at import: `BIG = months(137)` below
    // `months` computes a value a test may import and assert, an input no
    // row reads (#16973 review). A module that names the owner or another
    // function of the run outside its function bodies keeps the verdict.
    let used_otherwise = if reach.is_some() {
        owner.used_beyond_raises
    } else {
        owner.used_otherwise
    };
    if used_otherwise {
        return false;
    }
    // The caller has seen that the module never spells a method of `built`, so
    // the `class` line is no path and the method calls nothing that calls it.
    let run_names = |name: &String| {
        Some(name.as_str()) != built
            && (name == &owner.name || owners.iter().any(|o| &o.name == name))
    };
    let Some((module_names, module_classes)) = owner_source.and_then(|source| {
        let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<owner>") else {
            return None;
        };
        let names = names_outside(source, &module.body, |_| true)?;
        let classes = if reach.is_some() {
            class_mentions(source, &module.body)?
        } else {
            HashMap::new()
        };
        Some((names, classes))
    }) else {
        return false;
    };
    // A function of the owner's module that the owner calls, and that calls
    // the owner back, re-enters the changed line with an input no test row
    // spells: `months(1)` returning `default_months()`, which returns
    // `months(137)` (#19538). The test calls only the owner, so the caller
    // scans below see no other path. A caller the owner never reaches is a
    // helper, which those scans already read through its own tests.
    if built.is_none() && owner_source.is_some_and(|source| owner_called_back(source, owner)) {
        return false;
    }
    // Code that runs at import may name a class that is only defined
    // (#22099), since a test that uses it is judged below. It may name another
    // definition (a `conf: Conf` annotation, `MAIN = Conf(4)`) only in a module
    // where nothing leads back to the owner: a decorator that never names the
    // owner can still keep a function that calls it.
    if module_names.iter().any(|name| {
        let only_defined = name != &owner.name && module_classes.get(name.as_str()) == Some(&1);
        let harmless = reach.is_some_and(|reach| reach.alone && reach.apart.contains(name));
        run_names(name) && !only_defined && !harmless
    }) {
        return false;
    }
    // A module's own `__getattr__` runs for a name no definition shows:
    // `from m import lazy`.
    if reach.is_some_and(|reach| {
        reach.owner_reenters || reach.leading.iter().any(|name| name == "__getattr__")
    }) {
        return false;
    }
    // Code outside the test functions runs too: a module-level
    // `EXPECTED = months(137)`, a `setUp` storing `self.big = months(137)`,
    // a class attribute or a helper. A file whose code there names the owner
    // or any of the run's functions keeps the other rules' verdict.
    let outside_clear = |test: &PythonTest, read: bool| {
        let bindings = &test.constant_rebinding;
        bindings
            .names_outside_read_helpers
            .as_deref()
            .filter(|_| read)
            .or(bindings.outside_test_names.as_deref())
            .is_some_and(|names| {
                !names.iter().any(|name| {
                    name == &owner.name || owners.iter().any(|other| &other.name == name)
                })
            })
    };
    // Fail closed on imports (#16973 review): a test file whose names come
    // from anywhere but the owner's module under their own names, the
    // standard library or pytest may compute a separating input there (a
    // `tests/helpers.py` constant, a `conftest.py` value, an alias the scan
    // cannot follow). Code that may run outside the test function (a setup
    // hook, an autouse fixture, a module-level call, a `conftest.py` that
    // declares a fixture or hook) refuses too.
    //
    // The owner's own spellings are the ones the row reader resolves
    // (`owner_module_callees`): `from src.lib import months as m` gives `m`,
    // `import src.lib` gives `src.lib.months`. Those imports are accepted,
    // and the body scan holds every bare alias to the owner's own rule.
    let imports_closed = |test: &PythonTest, callees: &[String], read: bool| {
        test.bare_sibling_modules
            .iter()
            .all(|module| owner.file.starts_with(module))
            && !runs_unread_code(test, read)
            && test.imports.iter().all(|import| {
                let from_import = !import.source_module.is_empty();
                let module = if from_import {
                    import.source_module.as_str()
                } else {
                    import.imported.as_str()
                };
                let trusted_module = names_stdlib_module(module)
                    || module == "pytest"
                    || module.starts_with("pytest.");
                let owner_module =
                    from_import && import_source_module_matches_owner(import, owner, &test.file);
                let spells_owner = if from_import {
                    owner_module && import.imported == owner.name && callees.contains(&import.alias)
                } else {
                    callees.iter().any(|callee| {
                        callee
                            .rsplit_once('.')
                            .is_some_and(|(receiver, _)| receiver == import.alias)
                    })
                };
                spells_owner
                    || (import.alias == import.imported && (trusted_module || owner_module))
            })
    };
    // A method owner's rows read `obj.<owner>(...)` on any receiver; a
    // function's rows read only the spellings `owner_module_callees` gives.
    let read_whole = std::cell::RefCell::new(std::collections::BTreeMap::new());
    let plain = |test: &PythonTest| {
        let callees = owner_module_callees(test, owner);
        // One answer for each file; the scan reads every test of the run.
        let read = *read_whole
            .borrow_mut()
            .entry(test.file.clone())
            .or_insert_with(|| reads_its_helpers_whole(test, all_tests));
        imports_closed(test, &callees, read)
            // `Probe[5]` and `max(sizes, key=judge)` run code no call shows.
            && !reach.is_some_and(|reach| reach.leading.iter().any(|name| {
                test.body_text
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|word| word == name)
            }))
            && test.fixture_defs.is_empty()
            && test.value_helpers.is_empty()
            && outside_clear(test, read)
            && body_calls_enumerated(
                &test.body_text,
                &owner.name,
                &callees,
                method,
                AlsoInert {
                    // One the reader did not record (inside a list or a
                    // walrus) is an unread path.
                    callable_raises: if reach.is_some() {
                        test.assertions
                            .iter()
                            .filter(|assertion| {
                                assertion
                                    .callable_call
                                    .as_deref()
                                    .and_then(|call| call.split_once('('))
                                    .and_then(|(callee, _)| callee.rsplit('.').next())
                                    .is_some_and(|callee| callee.trim() == owner.name)
                            })
                            .count()
                    } else {
                        0
                    },
                    // `imports_closed` holds each import to its own name.
                    functions: test
                        .imports
                        .iter()
                        .filter(|import| {
                            reach.is_some_and(|reach| reach.apart.contains(&import.imported))
                                && import_source_module_matches_owner(import, owner, &test.file)
                        })
                        .map(|import| import.imported.as_str())
                        .chain(built)
                        .collect(),
                    methods: reach.map_or(&[], |reach| &reach.methods),
                    imported: test
                        .imports
                        .iter()
                        .map(|import| import.alias.as_str())
                        .collect(),
                    reaching: reach.map(|reach| &reach.reaching),
                },
            )
    };
    let related_plain = related_candidates.iter().all(|candidate| {
        matches!(
            candidate.relation,
            PythonRelationKind::SyntacticCall
                | PythonRelationKind::ImportAliasCall
                | PythonRelationKind::SameStem
                | PythonRelationKind::TestNameSimilarity
                | PythonRelationKind::FixtureName
        ) && plain(candidate.test)
    });
    // A test in a file no row is read from reaches the owner through any
    // other definition it imports from the module (#22099).
    let unread_file_apart = |test: &PythonTest| {
        test.imports
            .iter()
            .filter(|import| import_source_module_matches_owner(import, owner, &test.file))
            .all(|import| {
                reach.is_none_or(|reach| reach.apart.contains(&import.imported))
                    || !run_names(&import.imported)
            })
    };
    related_plain
        && (reach.is_none()
            || all_tests
                .iter()
                .filter(|test| {
                    !related_candidates
                        .iter()
                        .any(|candidate| candidate.test.file == test.file)
                })
                .all(unread_file_apart))
        && all_tests
            .iter()
            .filter(|test| {
                related_candidates
                    .iter()
                    .any(|candidate| candidate.test.file == test.file)
            })
            .all(plain)
        // A test that provably never runs passes no input at all, so it is
        // not another path (Devin review of #19080); a conditionally active
        // one may run and keeps the verdict.
        && helper_owner_call_candidates(owner, owners, all_tests)
            .iter()
            .all(|helper| super::test_activation::never_runs(helper.candidate.test).is_some())
        && !helper_caller_walk_incomplete(owner, owners)
        && !cross_module_callers_exceed_cap(owner, owners)
        && !all_tests
            .iter()
            .any(|test| calls_an_unknown_name_of_the_package(test, owner, owners))
}

/// Whether `test` calls a name that a module of the owner's package gives it
/// and that no function of the run has: `from pkg import label`, where
/// `pkg/__init__.py` holds `from .core import f as label`. A capitalized name
/// is taken for a class.
fn calls_an_unknown_name_of_the_package(
    test: &PythonTest,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    test.imports.iter().any(|import| {
        let package = import.source_module.split('.').next().unwrap_or_default();
        !package.is_empty()
            && !import.imported.starts_with(char::is_uppercase)
            && !owners.iter().any(|known| known.name == import.imported)
            && owner_import_modules_for(owner, &test.file)
                .iter()
                .any(|module| module.split('.').next() == Some(package))
            && !call_arglists_with_offsets(&test.body_text, &import.alias, false).is_empty()
    })
}

/// Whether code outside the test function may reach the owner. A helper whose
/// calls the test now holds as statements is `read` there (#22204).
fn runs_unread_code(test: &PythonTest, read: bool) -> bool {
    let bindings = &test.constant_rebinding;
    bindings.setup_reach || (bindings.implicit_reach && !(read && bindings.helper_reach_inlined))
}

/// Whether the test's file wrote every call of a helper into its tests and no
/// import of another test file names this file or a `*test*` folder it is in:
/// such a file may call the helper with an input of its own. A file without a
/// read test has no entry here and is not seen (RIPR-SPEC-0028).
fn reads_its_helpers_whole(test: &PythonTest, all_tests: &[PythonTest]) -> bool {
    if test.constant_rebinding.names_outside_read_helpers.is_none() {
        return false;
    }
    let mut own: Vec<&str> = test
        .file
        .parent()
        .into_iter()
        .flat_map(|folder| folder.components())
        .filter_map(|part| part.as_os_str().to_str())
        .filter(|part| part.contains("test"))
        .collect();
    own.extend(test.file.file_stem().and_then(|stem| stem.to_str()));
    // The tests of a file share one list, and most stand together.
    all_tests
        .chunk_by(|one, next| one.file == next.file)
        .filter_map(|tests| tests.first())
        .filter(|other| other.file != test.file)
        .all(|other| {
            let parts = &other.constant_rebinding.import_parts;
            !parts.iter().any(|part| own.contains(&part.as_str()))
        })
}

/// What `PythonTestRebinding::import_parts` holds, sorted and unique.
pub(super) fn import_parts(file: &std::path::Path, module: &[Stmt]) -> Vec<String> {
    let mut parts = std::collections::BTreeSet::new();
    super::module_constants::visit_statements(module, &mut |statement| {
        if !matches!(statement, Stmt::Import(_) | Stmt::ImportFrom(_)) {
            return;
        }
        let imports = super::owners_tests::collect_imports_from_statements(
            file,
            std::slice::from_ref(statement),
        );
        for import in imports {
            let names = [&import.source_module, &import.imported];
            let names = names.into_iter().flat_map(|name| name.split('.'));
            parts.extend(names.filter(|part| !part.is_empty()).map(str::to_string));
        }
    });
    parts.into_iter().collect()
}

/// Every name a test file spells outside its test functions and import
/// statements, sorted and unique; None when the file does not lex.
pub(super) fn names_outside_tests(source: &str, module: &[Stmt]) -> Option<Vec<String>> {
    names_outside_tests_and(source, module, &std::collections::BTreeSet::new())
}

/// The same, without the bodies of `helpers` that nothing in the file calls
/// (`helper_inline::helpers_read_whole`).
pub(super) fn names_outside_tests_and(
    source: &str,
    module: &[Stmt],
    helpers: &std::collections::BTreeSet<String>,
) -> Option<Vec<String>> {
    names_outside(source, module, |name| {
        name.starts_with("test") || helpers.contains(name)
    })
}

/// Every name a file spells outside the bodies of the functions
/// `skipped_def` selects (top level or one class deep) and its import
/// statements, sorted and unique; an f-string's replacement fields count as
/// code. A selected function's decorators, defaults and annotations run at
/// import, so they are read; only its `def` name, its parameters' names (a
/// test's stay) and its body are skipped. None
/// when the file or an f-string does not lex, or an f-string quotes text
/// around a replacement field the token scan cannot read.
pub(super) fn names_outside(
    source: &str,
    module: &[Stmt],
    skipped_def: impl Fn(&str) -> bool,
) -> Option<Vec<String>> {
    let mut skipped: Vec<std::ops::Range<usize>> = Vec::new();
    let mut defs: Vec<std::ops::Range<usize>> = Vec::new();
    let mut parameters = std::collections::BTreeSet::new();
    let span =
        |range: ast::text_size::TextRange| usize::from(range.start())..usize::from(range.end());
    let mut function = |statement: &Stmt| {
        let (name, args, range, body) = match statement {
            Stmt::FunctionDef(def) => (&def.name, &def.args, def.range, &def.body),
            Stmt::AsyncFunctionDef(def) => (&def.name, &def.args, def.range, &def.body),
            _ => return,
        };
        if !skipped_def(name.as_str()) {
            return;
        }
        // A test's parameter may ask for a fixture of that name. Any other
        // function's parameter only binds the name.
        if !name.starts_with("test") {
            let listed = args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs);
            let named = listed.map(|arg| &arg.def);
            let starred = args
                .vararg
                .as_deref()
                .into_iter()
                .chain(args.kwarg.as_deref());
            parameters.extend(
                named
                    .chain(starred)
                    .map(|arg| usize::from(arg.range.start())),
            );
        }
        let whole = span(range);
        let body_start = body.first().map_or(whole.end, |first| {
            usize::from(ast::Ranged::range(first).start())
        });
        skipped.push(body_start..whole.end);
        defs.push(whole);
    };
    for statement in module {
        match statement {
            Stmt::Import(_) | Stmt::ImportFrom(_) => {}
            Stmt::ClassDef(class) => class.body.iter().for_each(&mut function),
            _ => function(statement),
        }
    }
    for statement in module {
        if matches!(statement, Stmt::Import(_) | Stmt::ImportFrom(_)) {
            skipped.push(span(ast::Ranged::range(statement)));
        }
    }
    // The token walk reads the file in source order, so one forward cursor
    // over each set of ranges answers every containment question. Scanning
    // the whole set per token cost time quadratic in the number of selected
    // functions (#17318).
    let mut skipped = RangeCursor::new(skipped);
    let mut defs = RangeCursor::new(defs);
    let mut names = std::collections::BTreeSet::new();
    let mut after_def = false;
    for result in lex(source, Mode::Module) {
        let (tok, range) = result.ok()?;
        let at = usize::from(range.start());
        let follows_def = std::mem::replace(&mut after_def, matches!(tok, Tok::Def));
        if skipped.contains(at) {
            continue;
        }
        match tok {
            // A selected function's own name binds it; it calls nothing.
            Tok::Name { .. } if follows_def && defs.contains(at) => {}
            Tok::Name { .. } if parameters.contains(&at) => {}
            Tok::Name { name } => {
                names.insert(name);
            }
            // `f"{months(137)}"` calls the owner inside one string token.
            Tok::String { value, kind, .. } if kind.is_any_fstring() && value.contains('{') => {
                names.extend(fstring_names(&value)?);
            }
            _ => {}
        }
    }
    Some(names.into_iter().collect())
}

/// Whether a decorator is `dataclass`, called or not, which runs no method of
/// the class.
fn is_dataclass(decorator: &Expr) -> bool {
    let called = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    match called {
        Expr::Name(name) => name.id.as_str() == "dataclass",
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "dataclass"
                && matches!(attribute.value.as_ref(), Expr::Name(root)
                    if root.id.as_str() == "dataclasses")
        }
        _ => false,
    }
}

/// Whether defining the class calls none of its methods. A decorator or a
/// base with an `__init_subclass__` may keep or build the class (a registry),
/// and an `Enum` builds its members.
fn runs_nothing_when_defined(class: &ast::StmtClassDef) -> bool {
    class.keywords.is_empty()
        && class.decorator_list.iter().all(is_dataclass)
        && class.bases.iter().all(|base| {
            matches!(base, Expr::Name(base)
            if matches!(
                base.id.as_str(),
                "object" | "Exception" | "ValueError" | "TypeError" | "RuntimeError"
            ))
        })
}

/// How often a module spells the name of each top-level class that
/// `runs_nothing_when_defined` outside its functions and import statements,
/// the class's own header included; None when it does not lex.
fn class_mentions(source: &str, module: &[Stmt]) -> Option<HashMap<String, usize>> {
    let mut mentions: HashMap<String, usize> = HashMap::new();
    let mut inside: Vec<TextRange> = Vec::new();
    let body = |function: &[Stmt], range: TextRange| {
        function.first().map_or(range, |first| {
            TextRange::new(first.range().start(), range.end())
        })
    };
    let mut function = |stmt: &Stmt| match stmt {
        Stmt::FunctionDef(def) => inside.push(body(&def.body, def.range)),
        Stmt::AsyncFunctionDef(def) => inside.push(body(&def.body, def.range)),
        Stmt::Import(_) | Stmt::ImportFrom(_) => inside.push(stmt.range()),
        _ => {}
    };
    for stmt in module {
        if let Stmt::ClassDef(class) = stmt {
            if runs_nothing_when_defined(class) {
                mentions.insert(class.name.to_string(), 0);
            }
            class.body.iter().for_each(&mut function);
        } else {
            function(stmt);
        }
    }
    // Both come in source order.
    let mut at = 0;
    for result in lex(source, Mode::Module) {
        let (tok, range) = result.ok()?;
        while inside
            .get(at)
            .is_some_and(|skip| skip.end() <= range.start())
        {
            at += 1;
        }
        if inside
            .get(at)
            .is_some_and(|skip| skip.contains(range.start()))
        {
            continue;
        }
        match tok {
            Tok::Name { name } => {
                if let Some(count) = mentions.get_mut(name.as_str()) {
                    *count += 1;
                }
            }
            Tok::String { value, kind, .. } if kind.is_any_fstring() && value.contains('{') => {
                for name in fstring_names(&value)? {
                    if let Some(count) = mentions.get_mut(name.as_str()) {
                        *count += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Some(mentions)
}

/// Source ranges answered with one forward cursor.
///
/// The token walk asks about offsets that only move forward, so each range
/// is stepped over once instead of rescanned for every token; that scan was
/// quadratic in the number of selected functions (#17318). Ranges that
/// overlap or touch are merged, so the answer is the same as "is this
/// offset inside any of them".
struct RangeCursor {
    ranges: Vec<std::ops::Range<usize>>,
    next: usize,
}

impl RangeCursor {
    /// The ranges sorted by start, with the ones that overlap or touch
    /// merged into one.
    fn new(mut ranges: Vec<std::ops::Range<usize>>) -> Self {
        ranges.sort_by_key(|range| (range.start, range.end));
        let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        Self {
            ranges: merged,
            next: 0,
        }
    }

    /// Whether `at` falls inside one of the ranges. `at` must not move
    /// backwards.
    fn contains(&mut self, at: usize) -> bool {
        while self
            .ranges
            .get(self.next)
            .is_some_and(|range| range.end <= at)
        {
            self.next += 1;
        }
        self.ranges
            .get(self.next)
            .is_some_and(|range| range.contains(&at))
    }
}

/// The names an f-string's text spells, read by lexing the whole text as
/// code; None when it does not lex, or when it holds a quote: in
/// `f'"{months(137)}"'` the quotes would lex the field as one string and
/// hide the call.
fn fstring_names(text: &str) -> Option<Vec<String>> {
    if text.contains(['"', '\'']) {
        return None;
    }
    let code: String = text
        .chars()
        .map(|ch| {
            if matches!(ch, '{' | '}' | ':' | '!') {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let mut names = Vec::new();
    for result in lex(&code, Mode::Module) {
        if let Tok::Name { name } = result.ok()?.0 {
            names.push(name);
        }
    }
    Some(names)
}

/// Whether the owner reaches itself through functions of its own module
/// (#19538): the owner calls `fallback()`, which calls `owner(...)`, so the
/// changed line runs again on an input no test spells. Recursion counts.
/// Functions are the module's top-level `def`s and the methods of its
/// top-level classes; a nested `def` reads as part of the function holding
/// it. Calls are read from the tokens (`calls_in`): comments and string
/// literals do not count. Source the parser or lexer refuses, or an owner
/// whose `def` is not found, counts as called back.
fn owner_called_back(source: &str, owner: &PythonOwner) -> bool {
    let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<owner>") else {
        return true;
    };
    let mut functions: Vec<(&str, TextRange, bool)> = Vec::new();
    for stmt in &module.body {
        match stmt {
            Stmt::FunctionDef(function) => functions.push((&function.name, function.range, false)),
            Stmt::AsyncFunctionDef(function) => {
                functions.push((&function.name, function.range, false));
            }
            Stmt::ClassDef(class) => {
                for inner in &class.body {
                    match inner {
                        Stmt::FunctionDef(method) => {
                            functions.push((&method.name, method.range, true))
                        }
                        Stmt::AsyncFunctionDef(method) => {
                            functions.push((&method.name, method.range, true));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut tokens = Vec::new();
    for result in lex(source, Mode::Module) {
        let Ok((tok, range)) = result else {
            return true;
        };
        if !matches!(tok, Tok::Indent | Tok::Dedent) {
            tokens.push((tok, range));
        }
    }
    let plain: Vec<Tok> = tokens.iter().map(|(tok, _)| tok.clone()).collect();
    let imported = import_bound_names(&plain);
    // The owner's `def` line, as a byte offset into the source.
    let def_offset = source
        .split_inclusive('\n')
        .take(owner.start_line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let Some(start) = functions.iter().position(|(name, range, _)| {
        *name == owner.name.as_str()
            && u32::try_from(def_offset).is_ok_and(|offset| range.contains(TextSize::new(offset)))
    }) else {
        return true;
    };
    let mut seen = vec![false; functions.len()];
    let mut queue = vec![start];
    seen[start] = true;
    while let Some(at) = queue.pop() {
        let (_, range, _) = functions[at];
        let body: Vec<&Tok> = tokens
            .iter()
            .filter(|(_, token_range)| range.contains_range(*token_range))
            .map(|(tok, _)| tok)
            .collect();
        let called = calls_in(&body, &functions, &imported);
        if called.contains(&owner.name.as_str()) {
            return true;
        }
        for (index, (name, _, _)) in functions.iter().enumerate() {
            if !seen[index] && called.contains(name) {
                seen[index] = true;
                queue.push(index);
            }
        }
    }
    false
}

/// Which of `functions`' names the `body` tokens call: a bare `name(` (not a
/// `def name(` header); `recv.name(` on any receiver when some function so
/// named is a method; and for a module function, `mod.name(` whose receiver
/// chain starts at a name an import of the module binds (`import src.lib`).
/// Another receiver (`"a-b".count("-")`, `text.count(sep)`, `xs[0].count()`)
/// calls another object's method. An f-string replacement field that spells
/// `name(` counts on any receiver.
fn calls_in<'a>(
    body: &[&Tok],
    functions: &[(&'a str, TextRange, bool)],
    imported: &[&str],
) -> Vec<&'a str> {
    let known = |spelled: &str| {
        functions
            .iter()
            .find(|(name, _, _)| *name == spelled)
            .map(|(name, _, _)| *name)
    };
    let method = |spelled: &str| {
        functions
            .iter()
            .any(|(name, _, is_method)| *is_method && *name == spelled)
    };
    let is = |index: Option<usize>, want: &Tok| {
        index
            .and_then(|i| body.get(i))
            .is_some_and(|tok| *tok == want)
    };
    let mut called = Vec::new();
    for (i, tok) in body.iter().enumerate() {
        if let Tok::String { value, kind, .. } = tok
            && kind.is_any_fstring()
        {
            let fields = fstring_fields(value);
            for (name, _, _) in functions {
                if calls_own_name(&fields, name) && !called.contains(name) {
                    called.push(*name);
                }
            }
            continue;
        }
        let Tok::Name { name: spelled } = tok else {
            continue;
        };
        let Some(name) = known(spelled) else {
            continue;
        };
        let before = i.checked_sub(1);
        if !is(Some(i + 1), &Tok::Lpar) || is(before, &Tok::Def) || called.contains(&name) {
            continue;
        }
        let reaches = if !is(before, &Tok::Dot) || method(name) {
            true
        } else {
            // Walk the receiver chain back to its root: `src.lib.months(`.
            let mut at = i;
            let mut rooted = true;
            while is(at.checked_sub(1), &Tok::Dot) {
                match at.checked_sub(2) {
                    Some(prior) if matches!(body.get(prior), Some(Tok::Name { .. })) => at = prior,
                    // A literal, call or subscript receiver.
                    _ => {
                        rooted = false;
                        break;
                    }
                }
            }
            rooted
                && matches!(body.get(at), Some(Tok::Name { name: root }) if imported.contains(&root.as_str()))
        };
        if reaches {
            called.push(name);
        }
    }
    called
}

/// The replacement-field text of an f-string body, one field per line:
/// `{n} of {count(4)}` gives `n` and `count(4)`. Doubled braces are literal
/// text, not fields.
fn fstring_fields(value: &str) -> String {
    let mut fields = String::new();
    let mut depth = 0usize;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if depth == 0 && chars.peek() == Some(&c) => {
                chars.next();
            }
            '{' => {
                if depth > 0 {
                    fields.push(c);
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                fields.push(if depth == 0 { '\n' } else { c });
            }
            _ if depth > 0 => fields.push(c),
            _ => {}
        }
    }
    fields
}

/// Names the module's `import` statements bind, at any depth: the `as` name,
/// else the first name of each item (`import src.lib` binds `src`,
/// `from src import lib` binds `lib`).
fn import_bound_names(tokens: &[Tok]) -> Vec<&str> {
    let mut names = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        if *tok != Tok::Import {
            continue;
        }
        let end = tokens[i..]
            .iter()
            .position(|t| matches!(t, Tok::Newline | Tok::Semi | Tok::EndOfFile))
            .map_or(tokens.len(), |offset| i + offset);
        for item in tokens[i + 1..end].split(|t| *t == Tok::Comma) {
            let alias = item
                .iter()
                .position(|t| *t == Tok::As)
                .and_then(|at| item.get(at + 1));
            let bound = alias.or_else(|| item.iter().find(|t| matches!(t, Tok::Name { .. })));
            if let Some(Tok::Name { name }) = bound {
                names.push(name.as_str());
            }
        }
    }
    names
}

/// Which definitions of the owner's module lead to the owner.
#[derive(Default)]
struct ModuleReach {
    /// The top-level functions and classes that cannot.
    apart: Vec<String>,
    /// The methods of those classes.
    methods: Vec<String>,
    /// The names that may, the owner's own included.
    reaching: HashSet<String>,
    /// The top-level functions and classes that may, without the owner.
    leading: Vec<String>,
    /// The owner may run itself again through a class it names. A property or
    /// an operator needs no call (`Probe().ok`), so `owner_called_back` does
    /// not see it.
    owner_reenters: bool,
    /// Nothing but the owner leads to the owner, and the owner is not handed
    /// to a decorator, so no table or registry of the module can hold a way
    /// back to it.
    alone: bool,
}

impl ModuleReach {
    /// A function or class is apart when no statement it names, directly or
    /// through others, names the `changed` owner. A statement that uses
    /// `global`, looks names up at run time, calls the result of a call or a
    /// subscript, or imports from outside the standard library may reach
    /// anything (`from service import run`, where `run` calls the owner). The
    /// run-time lookups are the known ones: one bound to a local name first
    /// (`f = resolver(name)`, then `f(n)`) is seen only by its listed name. A
    /// word of a string counts as a name (`resolve_name("m.months")`), but not
    /// one of a docstring. `None` when the module does not parse or takes
    /// names it never spells from outside.
    fn of(
        source: &str,
        changed: &PythonOwner,
        is_project_module: impl Fn(&str) -> bool,
    ) -> Option<Self> {
        let owner = changed.name.as_str();
        const BY_NAME: [&str; 27] = [
            "__builtins__",
            "__import__",
            "_getframe",
            "attrgetter",
            "dir",
            "eval",
            "exec",
            "f_globals",
            "gc",
            "getattr",
            "getmembers",
            "globals",
            "import_module",
            "importlib",
            "inspect",
            "locals",
            "locate",
            "marshal",
            "methodcaller",
            "modules",
            "pickle",
            "pkgutil",
            "resolve_name",
            "runpy",
            "setattr",
            "shelve",
            "vars",
        ];
        // `module.__dict__`, `f.__globals__`, but not `super().__init__`.
        let is_reflective = |line: &[Tok], name: &str| {
            matches!(line, [.., Tok::Dot, Tok::Name { .. }])
                && name.starts_with("__")
                && name.ends_with("__")
                && !matches!(name, "__init__" | "__name__" | "__doc__")
        };
        let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<owner>") else {
            return None;
        };
        // The names each top-level statement spells, with its decorators.
        let mut spelled: Vec<HashSet<String>> = vec![HashSet::new(); module.body.len()];
        // Tokens and statements both come in source order.
        let mut at = 0;
        let mut line: Vec<Tok> = Vec::new();
        let mut beyond_stdlib = false;
        let mut starts_statement = true;
        for result in lex(source, Mode::Module) {
            let Ok((tok, range)) = result else {
                return None;
            };
            while module
                .body
                .get(at)
                .is_some_and(|stmt| stmt.range().end() <= range.start())
            {
                at += 1;
            }
            let Some(names) = spelled.get_mut(at) else {
                break;
            };
            if matches!(tok, Tok::Newline | Tok::Semi | Tok::Colon) {
                line.clear();
                beyond_stdlib = false;
            } else if !matches!(tok, Tok::Indent | Tok::Dedent) {
                line.push(tok.clone());
                match imported_module(&line) {
                    Some(module) if names_stdlib_module(module) && !is_project_module(module) => {}
                    Some(_) => {
                        names.insert(owner.to_string());
                        beyond_stdlib = true;
                    }
                    None => {}
                }
                // `from service import *` binds names this module never spells.
                if beyond_stdlib
                    && matches!(line.as_slice(), [Tok::From, .., Tok::Import, Tok::Star])
                {
                    return None;
                }
            }
            // A docstring that mentions the owner runs nothing.
            let docstring = starts_statement && matches!(tok, Tok::String { .. });
            starts_statement = matches!(tok, Tok::Newline | Tok::Indent | Tok::Dedent);
            if docstring {
                continue;
            }
            match tok {
                Tok::Name { name } => {
                    if BY_NAME.contains(&name.as_str()) || is_reflective(&line, &name) {
                        names.insert(owner.to_string());
                    }
                    names.insert(name);
                }
                // A call of what another call or a subscript gives may be of any
                // function: `locate(name)(n)`, `table[name](n)`.
                Tok::Lpar if matches!(line.as_slice(), [.., Tok::Rpar | Tok::Rsqb, Tok::Lpar]) => {
                    names.insert(owner.to_string());
                }
                Tok::Global => {
                    names.insert(owner.to_string());
                }
                Tok::String { value, .. } => {
                    names.extend(
                        value
                            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .map(str::to_string),
                    );
                }
                _ => {}
            }
        }
        let mut spelled_by: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, names) in spelled.iter().enumerate() {
            for name in names {
                spelled_by.entry(name).or_default().push(at);
            }
        }
        let bound = |at: usize| -> Vec<String> {
            match module.body.get(at) {
                Some(Stmt::FunctionDef(function)) => vec![function.name.to_string()],
                Some(Stmt::AsyncFunctionDef(function)) => vec![function.name.to_string()],
                Some(Stmt::ClassDef(class)) => vec![class.name.to_string()],
                // A docstring and `__all__` bind nothing that runs.
                Some(Stmt::Expr(text)) if matches!(text.value.as_ref(), Expr::Constant(_)) => {
                    Vec::new()
                }
                Some(Stmt::Assign(assign)) if matches!(assign.targets.as_slice(), [Expr::Name(name)] if name.id.as_str() == "__all__") => {
                    Vec::new()
                }
                // Any name of another statement may be what it binds.
                _ => spelled
                    .get(at)
                    .map_or_else(Vec::new, |names| names.iter().cloned().collect()),
            }
        };
        let mut settled = vec![false; spelled.len()];
        let mut reaching = HashSet::from([owner.to_string()]);
        let mut queue = vec![owner.to_string()];
        while let Some(name) = queue.pop() {
            for at in spelled_by.get(name.as_str()).into_iter().flatten() {
                if std::mem::replace(&mut settled[*at], true) {
                    continue;
                }
                for name in bound(*at) {
                    if reaching.insert(name.clone()) {
                        queue.push(name);
                    }
                }
            }
        }
        // The owner itself and what the module imports are read elsewhere.
        let leading: Vec<&Stmt> = module
            .body
            .iter()
            .zip(&settled)
            .filter(|(stmt, settled)| {
                **settled && !matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_))
            })
            .map(|(stmt, _)| stmt)
            .filter(|stmt| match stmt {
                Stmt::FunctionDef(function) => function.name.as_str() != owner,
                Stmt::AsyncFunctionDef(function) => function.name.as_str() != owner,
                _ => true,
            })
            .collect();
        let mut reach = Self {
            alone: leading.is_empty()
                && changed
                    .decorators
                    .iter()
                    .all(|name| matches!(name.as_str(), "staticmethod" | "classmethod")),
            // A decorator may keep or call what it is given (`atexit.register`).
            owner_reenters: leading.iter().any(|stmt| given_to_decorator(stmt))
                || reenters_through_class(changed, &module.body, &spelled, &reaching, bound),
            leading: leading
                .iter()
                .filter_map(|stmt| match stmt {
                    Stmt::FunctionDef(function) => Some(function.name.to_string()),
                    Stmt::AsyncFunctionDef(function) => Some(function.name.to_string()),
                    Stmt::ClassDef(class) => Some(class.name.to_string()),
                    _ => None,
                })
                .collect(),
            ..Self::default()
        };
        for stmt in &module.body {
            match stmt {
                Stmt::FunctionDef(function) if !reaching.contains(function.name.as_str()) => {
                    reach.apart.push(function.name.to_string());
                }
                Stmt::ClassDef(class) if !reaching.contains(class.name.as_str()) => {
                    reach.apart.push(class.name.to_string());
                    reach
                        .methods
                        .extend(class.body.iter().filter_map(|inner| match inner {
                            Stmt::FunctionDef(method) => Some(method.name.to_string()),
                            _ => None,
                        }));
                }
                _ => {}
            }
        }
        reach.methods.retain(|name| !reaching.contains(name));
        reach.reaching = reaching;
        Some(reach)
    }
}

/// Whether a function or class, or a method of the class, has a decorator
/// other than the ones that only describe it.
fn given_to_decorator(stmt: &Stmt) -> bool {
    let kept = |decorators: &[Expr]| {
        !decorators.iter().all(|decorator| {
            is_dataclass(decorator)
                || matches!(decorator, Expr::Name(name)
                    if matches!(name.id.as_str(), "staticmethod" | "classmethod" | "property"))
        })
    };
    match stmt {
        Stmt::FunctionDef(function) => kept(&function.decorator_list),
        Stmt::AsyncFunctionDef(function) => kept(&function.decorator_list),
        Stmt::ClassDef(class) => {
            kept(&class.decorator_list) || class.body.iter().any(given_to_decorator)
        }
        _ => false,
    }
}

/// Whether the owner names, directly or through other definitions, a class
/// among the `reaching` names, through which it may run itself again.
/// `spelled` holds the names of each statement of the module.
fn reenters_through_class(
    owner: &PythonOwner,
    module: &[Stmt],
    spelled: &[HashSet<String>],
    reaching: &HashSet<String>,
    bound: impl Fn(usize) -> Vec<String>,
) -> bool {
    let is_reaching_class = |name: &str| {
        reaching.contains(name)
            && module
                .iter()
                .any(|stmt| matches!(stmt, Stmt::ClassDef(class) if class.name.as_str() == name))
    };
    let mut bound_by: HashMap<String, Vec<usize>> = HashMap::new();
    for at in 0..spelled.len() {
        for name in bound(at) {
            bound_by.entry(name).or_default().push(at);
        }
    }
    let mut seen = HashSet::from([owner.name.clone()]);
    let mut queue = vec![owner.name.clone()];
    while let Some(name) = queue.pop() {
        if is_reaching_class(&name) {
            return true;
        }
        for at in bound_by.remove(&name).into_iter().flatten() {
            for next in spelled.get(at).into_iter().flatten() {
                if seen.insert(next.clone()) {
                    queue.push(next.clone());
                }
            }
        }
    }
    false
}

/// The top-level module the last token of `line`, the tokens of a statement so
/// far, names as imported: `service` in `import os, service` and in
/// `from service import`; empty for a relative import.
fn imported_module(line: &[Tok]) -> Option<&str> {
    match line {
        [Tok::From, Tok::Dot | Tok::Ellipsis] => Some(""),
        [Tok::From, Tok::Name { name }]
        | [Tok::Import, .., Tok::Comma, Tok::Name { name }]
        | [Tok::Import, Tok::Name { name }] => Some(name),
        _ => None,
    }
}

/// What a test may do besides calling the owner, for [`owner_calls_all_read`].
struct AlsoInert<'a> {
    /// How many callable-form `raises` calls of the owner the reader recorded.
    callable_raises: usize,
    /// Imported functions and classes that cannot reach the owner.
    functions: Vec<&'a str>,
    /// Methods of the owner's module that cannot reach the owner.
    methods: &'a [String],
    /// The names the test file imports: `json.load(...)` is no call of a
    /// method `load`.
    imported: Vec<&'a str>,
    /// The names that may reach the owner, for a caller that refuses them as
    /// values too (`apply(cap, 9)`, where `cap` calls the owner).
    reaching: Option<&'a HashSet<String>>,
}

/// Whether a test's text names the owner, under its own name or a bare
/// import alias, only in direct calls and calls nothing else that could
/// reach it; false when the text does not lex or holds an f-string with a
/// replacement field, whose code the token scan cannot read. For a function
/// owner an attribute call counts only under a spelling the row reader
/// enumerates (`callees`): `m = src.lib; m.months(137)` is read by no row.
fn body_calls_enumerated(
    body: &str,
    owner: &str,
    callees: &[String],
    method: bool,
    mut also: AlsoInert<'_>,
) -> bool {
    let aliases: Vec<&str> = callees
        .iter()
        .map(String::as_str)
        .filter(|callee| !callee.contains('.') && *callee != owner)
        .collect();
    let mut tokens = Vec::new();
    for result in lex(body, Mode::Module) {
        let Ok((tok, _)) = result else {
            return false;
        };
        if let Tok::String { value, kind, .. } = &tok
            && kind.is_any_fstring()
            && value.contains('{')
        {
            return false;
        }
        if !matches!(tok, Tok::Newline | Tok::Indent | Tok::Dedent) {
            tokens.push(tok);
        }
    }
    let name = |index: Option<usize>| -> Option<&str> {
        match tokens.get(index?) {
            Some(Tok::Name { name }) => Some(name.as_str()),
            _ => None,
        }
    };
    let is = |index: Option<usize>, want: &Tok| index.and_then(|i| tokens.get(i)) == Some(want);
    for (i, tok) in tokens.iter().enumerate() {
        if matches!(tok, Tok::Lambda) {
            return false;
        }
        let Tok::Name { name: spelled } = tok else {
            continue;
        };
        let before = i.checked_sub(1);
        let attribute = is(before, &Tok::Dot);
        let called = is(Some(i + 1), &Tok::Lpar);
        if is(before, &Tok::Def) || is(before, &Tok::Class) {
            continue;
        }
        if spelled.as_str() == owner || (!attribute && aliases.contains(&spelled.as_str())) {
            // The owner as a value, an alias or a decorator argument is a
            // path no row reads.
            if !called {
                // `<root>.raises(<name>, <owner>, ...)`, which passes only
                // the arguments that follow, or `self.assertRaisesRegex` with
                // its pattern between the two.
                let pattern = matches!(
                    i.checked_sub(2).and_then(|at| tokens.get(at)),
                    Some(Tok::String { .. })
                ) && is(i.checked_sub(3), &Tok::Comma);
                let error = i.checked_sub(if pattern { 4 } else { 2 });
                let back = |by: usize| error.and_then(|at| at.checked_sub(by));
                if also.callable_raises > 0
                    && !attribute
                    && is(before, &Tok::Comma)
                    && name(error).is_some()
                    && is(back(1), &Tok::Lpar)
                    && is(back(3), &Tok::Dot)
                    && match (name(back(4)), name(back(2))) {
                        (Some("pytest"), Some("raises")) | (Some("self"), Some("assertRaises")) => {
                            !pattern
                        }
                        (Some("self"), Some("assertRaisesRegex")) => pattern,
                        _ => false,
                    }
                {
                    also.callable_raises -= 1;
                    continue;
                }
                return false;
            }
            if attribute && !method {
                // The whole dotted receiver chain, `src.lib.months`.
                let mut parts = vec![spelled.as_str()];
                let mut at = i;
                while is(at.checked_sub(1), &Tok::Dot) {
                    let Some(part) = name(at.checked_sub(2)) else {
                        return false;
                    };
                    parts.push(part);
                    at -= 2;
                }
                parts.reverse();
                let dotted = parts.join(".");
                if !callees.iter().any(|callee| callee == &dotted) {
                    return false;
                }
            }
            continue;
        }
        if !called {
            if also
                .reaching
                .is_some_and(|reaching| reaching.contains(spelled.as_str()))
            {
                return false;
            }
            continue;
        }
        let allowed = if attribute {
            let receiver = name(i.checked_sub(2));
            let root_is_pytest = receiver == Some("pytest")
                || (receiver.is_some()
                    && is(i.checked_sub(3), &Tok::Dot)
                    && name(i.checked_sub(4)) == Some("pytest"));
            // `asyncio.run(limit(5))` runs the coroutine it is given.
            let runs_coroutine =
                receiver == Some("asyncio") && spelled == "run" && !is(i.checked_sub(3), &Tok::Dot);
            root_is_pytest
                || runs_coroutine
                || (receiver == Some("self")
                    && !is(i.checked_sub(3), &Tok::Dot)
                    && spelled.starts_with("assert"))
                || (also.methods.contains(spelled)
                    && match receiver {
                        Some(object) => {
                            !is(i.checked_sub(3), &Tok::Dot) && !also.imported.contains(&object)
                        }
                        None => constructed(&tokens, i.checked_sub(2)),
                    })
        } else {
            // `sorted(rows, key=cap)` runs `cap`, which only the caller that
            // refuses such values may leave aside (#23231).
            INERT_BUILTINS.contains(&spelled.as_str())
                || spelled.as_str() == "sorted" && also.reaching.is_some()
                || also.functions.contains(&spelled.as_str())
        };
        if !allowed {
            return false;
        }
    }
    true
}

/// `return param == "lit"` to `return param.lower() == "lit"` when every strong
/// related call binds `param` to a string both comparisons treat the same
/// (#21865 row check for credited `is expect` gates).
fn added_lower_on_param_compare_evidence(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.term_facts.calls_own_name()
    {
        return None;
    }
    let (_, old_expr, old_text) = statement_expression(old_line)?;
    let (_, new_expr, new_text) = statement_expression(new_line)?;
    let (param, lit) = param_name_eq_string_literal(&old_expr)?;
    let (param2, lit2) = param_lower_eq_string_literal(&new_expr)?;
    if param != param2 || lit != lit2 {
        return None;
    }
    if !owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == param)
        || !owner.term_facts.is_stable_parameter(&param)
    {
        return None;
    }
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    for row in &rows {
        let input = row_string_value(row.values.get(&param)?)?;
        let old_bool = input == lit;
        let new_bool = input.to_lowercase() == lit;
        if old_bool != new_bool {
            return None;
        }
    }
    let example = owner_source
        .is_some_and(|source| runs_on_every_call(source, owner, line))
        .then(|| lower_compare_witness(&lit))
        .flatten();
    Some(PythonCallVariantEvidence {
        discriminator: format!(
            "`{param}` with a value that `{old_text}` and `{new_text}` evaluate differently{}",
            match example {
                Some(example) => format!(", such as `\"{example}\"`"),
                None => String::new(),
            }
        ),
        old_call: old_text,
        new_call: new_text,
    })
}

fn param_name_eq_string_literal(expr: &Expr) -> Option<(String, String)> {
    let Expr::Compare(compare) = expr else {
        return None;
    };
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let Expr::Name(left) = compare.left.as_ref() else {
        return None;
    };
    let Expr::Constant(ast::ExprConstant {
        value: ast::Constant::Str(lit),
        ..
    }) = right
    else {
        return None;
    };
    Some((left.id.to_string(), lit.clone()))
}

fn param_lower_eq_string_literal(expr: &Expr) -> Option<(String, String)> {
    let Expr::Compare(compare) = expr else {
        return None;
    };
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let Expr::Constant(ast::ExprConstant {
        value: ast::Constant::Str(lit),
        ..
    }) = right
    else {
        return None;
    };
    let Expr::Call(call) = compare.left.as_ref() else {
        return None;
    };
    if !call.args.is_empty() || !call.keywords.is_empty() {
        return None;
    }
    let Expr::Attribute(attr) = call.func.as_ref() else {
        return None;
    };
    if attr.attr.as_str() != "lower" {
        return None;
    }
    let Expr::Name(name) = attr.value.as_ref() else {
        return None;
    };
    Some((name.id.to_string(), lit.clone()))
}

fn row_string_value(text: &str) -> Option<String> {
    literal(text).and_then(|value| match value {
        Value::Str(text) => Some(text),
        _ => None,
    })
}

fn lower_compare_witness(lit: &str) -> Option<String> {
    let upper = lit.to_uppercase();
    (upper != lit && upper.to_lowercase() == lit).then_some(upper)
}

/// Whether the token at `end` closes a call by plain name, `Box(3)`. That call
/// is judged on its own.
fn constructed(tokens: &[Tok], end: Option<usize>) -> bool {
    let mut depth = 0usize;
    for at in (0..=end.unwrap_or(0)).rev() {
        match tokens.get(at) {
            Some(Tok::Rpar) => depth += 1,
            Some(Tok::Lpar) if depth == 1 => {
                let before = |back: usize| at.checked_sub(back).and_then(|at| tokens.get(at));
                return matches!(before(1), Some(Tok::Name { .. }))
                    && !matches!(before(2), Some(Tok::Dot));
            }
            Some(Tok::Lpar) => depth = depth.saturating_sub(1),
            _ if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// The old and new expression of a `return <expr>` or `<name> = <expr>`
/// line pair whose expressions have the same supported shape and differ at
/// one or more numeric literals, with their source spellings. The token scan
/// cannot see inside an f-string (the lexer yields it as one string token),
/// so the comparison is structural; the per-input evaluation below remains
/// the semantic guard.
fn changed_expression(old_line: &str, new_line: &str) -> Option<(Expr, Expr, String, String)> {
    // A line that also changes its block changes which code runs around it.
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let (old_target, old_expr, old_text) = statement_expression(old_line)?;
    let (new_target, new_expr, new_text) = statement_expression(new_line)?;
    if old_target != new_target || !shape_difference(&old_expr, &new_expr)? {
        return None;
    }
    Some((old_expr, new_expr, old_text, new_text))
}

/// Whether two expressions have the same shape in the grammar [`readable`]
/// models and, when they do, whether a numeric literal differs. Numeric
/// literal positions match whatever their values are; every other constant,
/// name, operator and f-string literal must be identical. None means the
/// shapes differ or the grammar is outside the rule.
fn shape_difference(old: &Expr, new: &Expr) -> Option<bool> {
    match (old, new) {
        (Expr::Constant(old), Expr::Constant(new)) => match (&old.value, &new.value) {
            (
                ast::Constant::Int(_) | ast::Constant::Float(_),
                ast::Constant::Int(_) | ast::Constant::Float(_),
            ) => Some(old.value != new.value),
            (ast::Constant::Bool(old), ast::Constant::Bool(new)) => (old == new).then_some(false),
            _ => None,
        },
        (Expr::Name(old), Expr::Name(new)) => (old.id == new.id).then_some(false),
        (Expr::UnaryOp(old), Expr::UnaryOp(new)) => {
            if old.op != new.op {
                return None;
            }
            shape_difference(&old.operand, &new.operand)
        }
        (Expr::BinOp(old), Expr::BinOp(new)) => {
            if old.op != new.op {
                return None;
            }
            fold_shape_difference(
                [
                    (old.left.as_ref(), new.left.as_ref()),
                    (old.right.as_ref(), new.right.as_ref()),
                ]
                .into_iter(),
            )
        }
        (Expr::BoolOp(old), Expr::BoolOp(new)) => {
            if old.op != new.op || old.values.len() != new.values.len() {
                return None;
            }
            fold_shape_difference(old.values.iter().zip(&new.values))
        }
        (Expr::IfExp(old), Expr::IfExp(new)) => fold_shape_difference(
            [
                (old.test.as_ref(), new.test.as_ref()),
                (old.body.as_ref(), new.body.as_ref()),
                (old.orelse.as_ref(), new.orelse.as_ref()),
            ]
            .into_iter(),
        ),
        (Expr::Compare(old), Expr::Compare(new)) => {
            if old.comparators.len() != new.comparators.len() {
                return None;
            }
            // `0 <= n < 10` to `0 <= n <= 10` (#22036): the operands stay and
            // an operator changes.
            let operands = fold_shape_difference(
                [(old.left.as_ref(), new.left.as_ref())]
                    .into_iter()
                    .chain(old.comparators.iter().zip(&new.comparators)),
            )?;
            Some(operands || old.ops != new.ops)
        }
        (Expr::Call(old), Expr::Call(new)) => {
            if modeled_builtin(&old.func).is_none()
                || modeled_builtin(&old.func) != modeled_builtin(&new.func)
                || !old.keywords.is_empty()
                || !new.keywords.is_empty()
                || old.args.len() != new.args.len()
            {
                return None;
            }
            fold_shape_difference(old.args.iter().zip(&new.args))
        }
        (Expr::JoinedStr(old), Expr::JoinedStr(new)) => {
            if old.values.len() != new.values.len() {
                return None;
            }
            let mut numeric = false;
            for (old, new) in old.values.iter().zip(&new.values) {
                numeric |= match (old, new) {
                    (Expr::Constant(old), Expr::Constant(new)) => match (&old.value, &new.value) {
                        (ast::Constant::Str(old), ast::Constant::Str(new)) => {
                            (old == new).then_some(false)?
                        }
                        _ => return None,
                    },
                    (Expr::FormattedValue(old), Expr::FormattedValue(new)) => {
                        if old.conversion != ast::ConversionFlag::None
                            || new.conversion != ast::ConversionFlag::None
                            || old.format_spec.is_some()
                            || new.format_spec.is_some()
                        {
                            return None;
                        }
                        shape_difference(&old.value, &new.value)?
                    }
                    _ => return None,
                };
            }
            Some(numeric)
        }
        _ => None,
    }
}

fn fold_shape_difference<'a>(pairs: impl Iterator<Item = (&'a Expr, &'a Expr)>) -> Option<bool> {
    let mut numeric = false;
    for (old, new) in pairs {
        numeric |= shape_difference(old, new)?;
    }
    Some(numeric)
}

/// The assigned name (or None for a `return`), the expression and its
/// spelling of a one-statement line.
pub(super) fn statement_expression(line: &str) -> Option<(Option<String>, Expr, String)> {
    let text = line.trim();
    let Mod::Module(module) = parse(text, Mode::Module, "<changed line>").ok()? else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let (target, value) = match statement {
        Stmt::Return(ret) => (None, ret.value.as_deref()?),
        Stmt::Assign(assign) => {
            let [Expr::Name(name)] = assign.targets.as_slice() else {
                return None;
            };
            (Some(name.id.to_string()), assign.value.as_ref())
        }
        _ => return None,
    };
    let spelled = super::source_utils::text_for_range(text, ast::Ranged::range(value));
    Some((target, value.clone(), spelled))
}

/// Whether the evaluator models every node of the expression, collecting the
/// names it reads. Calls other than `round` and `bool` are refused here, so the
/// evaluator's model, receiver and forwarder paths never apply.
fn readable(expr: &Expr, names: &mut Vec<String>) -> bool {
    match expr {
        Expr::Constant(constant) => matches!(
            constant.value,
            ast::Constant::Int(_) | ast::Constant::Float(_) | ast::Constant::Bool(_)
        ),
        Expr::Name(name) => {
            names.push(name.id.to_string());
            true
        }
        Expr::UnaryOp(unary) => {
            !matches!(unary.op, ast::UnaryOp::Invert) && readable(&unary.operand, names)
        }
        Expr::BinOp(binary) => readable(&binary.left, names) && readable(&binary.right, names),
        Expr::BoolOp(bool_op) => bool_op.values.iter().all(|value| readable(value, names)),
        Expr::IfExp(conditional) => {
            readable(&conditional.test, names)
                && readable(&conditional.body, names)
                && readable(&conditional.orelse, names)
        }
        Expr::Compare(compare) => {
            readable(&compare.left, names)
                && compare
                    .comparators
                    .iter()
                    .all(|comparator| readable(comparator, names))
        }
        Expr::Call(call) => {
            call.keywords.is_empty()
                && match (modeled_builtin(&call.func), call.args.as_slice()) {
                    (Some(_), [argument]) => readable(argument, names),
                    (Some("round"), [argument, digits]) => {
                        readable(argument, names) && readable(digits, names)
                    }
                    _ => false,
                }
        }
        // One plain replacement field with fixed literal text around it. The
        // value is compared by type and exact numeric bits rather than by a
        // rendered string, so adjacent replacements (whose output boundary is
        // ambiguous) and user formatting stay outside the rule.
        Expr::JoinedStr(joined) => {
            let mut replacements = 0usize;
            joined.values.iter().all(|part| match part {
                Expr::Constant(constant) => matches!(constant.value, ast::Constant::Str(_)),
                Expr::FormattedValue(formatted)
                    if formatted.conversion == ast::ConversionFlag::None
                        && formatted.format_spec.is_none() =>
                {
                    replacements += 1;
                    readable(&formatted.value, names)
                }
                _ => false,
            }) && replacements == 1
        }
        _ => false,
    }
}

/// The builtin a call names, when the evaluator models it.
fn modeled_builtin(func: &Expr) -> Option<&str> {
    match func {
        Expr::Name(name) if matches!(name.id.as_str(), "round" | "bool") => Some(name.id.as_str()),
        _ => None,
    }
}

fn calls_builtin(expr: &Expr) -> bool {
    match expr {
        Expr::Call(_) => true,
        Expr::UnaryOp(unary) => calls_builtin(&unary.operand),
        Expr::BinOp(binary) => calls_builtin(&binary.left) || calls_builtin(&binary.right),
        Expr::BoolOp(bool_op) => bool_op.values.iter().any(calls_builtin),
        Expr::IfExp(conditional) => {
            calls_builtin(&conditional.test)
                || calls_builtin(&conditional.body)
                || calls_builtin(&conditional.orelse)
        }
        Expr::Compare(compare) => {
            calls_builtin(&compare.left) || compare.comparators.iter().any(calls_builtin)
        }
        Expr::JoinedStr(joined) => joined.values.iter().any(calls_builtin),
        Expr::FormattedValue(formatted) => calls_builtin(&formatted.value),
        _ => false,
    }
}

fn scope<'a>(bindings: &'a [(String, Value)], zero: &'a Value) -> Scope<'a> {
    Scope {
        constant: "",
        value: zero,
        parameters: Some(bindings),
        constant_spellings: &[],
        reader_spellings: &[],
        reader: None,
        model: None,
        receiver: None,
        floats: true,
        callee: None,
    }
}

/// The expression's value with the parameters bound; None when the evaluator
/// cannot decide it.
pub(super) fn run(expr: &Expr, bindings: &[(String, Value)]) -> Option<Value> {
    let zero = Value::Int(0);
    evaluate(expr, &scope(bindings, &zero))
}

/// A value used only to decide whether old and new render alike. For the one
/// plain replacement field admitted in an f-string, this is a type-and-bits
/// key rather than Python's rendered text: equal keys imply equal values and
/// therefore equal rendering, while collisions across different value kinds
/// only refuse the gate conservatively.
fn run_for_comparison(expr: &Expr, bindings: &[(String, Value)]) -> Option<Value> {
    let zero = Value::Int(0);
    comparison_value(expr, &scope(bindings, &zero))
}

fn comparison_value(expr: &Expr, scope: &Scope<'_>) -> Option<Value> {
    // `return bool(n < 10)`: only the whole expression, since the evaluator
    // does not model the call.
    if let Expr::Call(call) = expr
        && modeled_builtin(&call.func) == Some("bool")
        && let [argument] = call.args.as_slice()
    {
        return Some(Value::Bool(evaluate(argument, scope)?.truthy()));
    }
    let Expr::JoinedStr(joined) = expr else {
        return evaluate(expr, scope);
    };
    let mut out = String::new();
    for part in &joined.values {
        let value = match part {
            Expr::Constant(constant) => match &constant.value {
                ast::Constant::Str(value) => value.clone(),
                _ => return None,
            },
            Expr::FormattedValue(formatted)
                if formatted.conversion == ast::ConversionFlag::None
                    && formatted.format_spec.is_none() =>
            {
                comparison_key(&evaluate(&formatted.value, scope)?)?
            }
            _ => return None,
        };
        if out.len().checked_add(value.len())? > 64 * 1024 {
            return None;
        }
        out.push_str(&value);
    }
    Some(Value::Str(out))
}

/// An injective key of the scalar values the evaluator can interpolate. A
/// table has no plain `str` rendering this rule relies on.
fn comparison_key(value: &Value) -> Option<String> {
    match value {
        Value::Int(value) => Some(format!("i:{value}")),
        Value::Bool(value) => Some(format!("b:{value}")),
        Value::Float(value) => Some(format!("f:{:016x}", value.to_bits())),
        Value::Str(value) => Some(format!("s:{}:{value}", value.len())),
        Value::Table(_) => None,
    }
}

/// A call's literal argument as a value: a number, a bool or a string, with
/// a sign; None for anything else.
pub(super) fn literal(text: &str) -> Option<Value> {
    let Mod::Expression(expression) = parse(text.trim(), Mode::Expression, "<argument>").ok()?
    else {
        return None;
    };
    let body = expression.body.as_ref();
    let operand = match body {
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd) => {
            unary.operand.as_ref()
        }
        other => other,
    };
    if !matches!(
        operand,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Int(_)
                | ast::Constant::Float(_)
                | ast::Constant::Bool(_)
                | ast::Constant::Str(_),
            ..
        })
    ) {
        return None;
    }
    run(body, &[])
}

/// Python would print and compare the two results alike: the same type and
/// value, a float bit for bit (`0.0` and `-0.0` differ under `repr`).
fn same_value(old: &Value, new: &Value) -> bool {
    match (old, new) {
        (Value::Float(old), Value::Float(new)) => old.to_bits() == new.to_bits(),
        (Value::Int(old), Value::Int(new)) => old == new,
        (Value::Bool(old), Value::Bool(new)) => old == new,
        (Value::Str(old), Value::Str(new)) => old == new,
        _ => false,
    }
}

/// The first non-negative integer the two versions evaluate differently,
/// within a bounded search.
fn first_difference(old: &Expr, new: &Expr, param: &str) -> Option<i128> {
    (0..=EXAMPLE_SEARCH_LIMIT).find(|&candidate| {
        let bindings = [(param.to_string(), Value::Int(candidate))];
        match (run(old, &bindings), run(new, &bindings)) {
            (Some(old), Some(new)) => !same_value(&old, &new),
            _ => false,
        }
    })
}
