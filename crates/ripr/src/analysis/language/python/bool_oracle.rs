//! Bare boolean assertions on a `bool`-returning owner (#9542).
//!
//! `assert is_adult(18)` and `assert not is_adult(17)` are exact pins when
//! `is_adult` returns a `bool`: the first fails on `False`, the second on
//! `True`, and nothing else can reach either. Extraction cannot tell, because
//! the callee lives in another file, so it records the assertion as smoke and
//! keeps the call in [`PythonBareBoolCall`](super::PythonBareBoolCall). This
//! pass runs once owners and tests are both known and re-reads such an
//! assertion as `f(lit, ..) == True` / `== False` when exactly one workspace
//! function owner is its callee and that owner provably returns a `bool` for
//! the literal arguments the assertion passes.
//!
//! "Provably" is deliberately narrow, because a wrong exact credit hides a
//! missing test. The owner must be an undecorated, non-async, non-generator
//! function with no `*args` / `**kwargs`, and either
//!
//! - declare `-> bool`, or
//! - leave by `return <expr>` or `raise` on every path ([`every_return`]) where
//!   each `<expr>` is a comparison, a `not`, a `True`/`False` literal, or an
//!   `and` / `or` whose every operand is one of those or a parameter that the
//!   assertion binds to a `True`/`False` literal.
//!
//! The name must also have no other binding anywhere in the owner's module
//! (imports, `if`/`try` redefinitions, `del`, loops), the owner must not be a
//! generator, and the test file must not patch, mock or rebind the callee
//! (patching of other names, such as `monkeypatch.setenv`, is not a rebinding;
//! see [`patch_scope`]). A
//! `Compare` is taken as a `bool`; a type with a custom `__eq__` returning
//! another value is an accepted residual.
//!
//! A plain-name argument counts only when it is a direct pytest parametrize
//! argname of the test with recorded cases, unbound by the body and not a
//! Hypothesis input ([`settle_parametrized_names`], #15310): each generated
//! case then calls the owner with that row's value, as a literal call would.
//!
//! `assert f(x) is want` pins the result the way `is True` does when `want` is
//! such an argname and every recorded case gives it `True`, `False`, or `None`
//! on an inline parametrize table (#21441, #21865); it needs no `bool` owner.
//!
//! A `bool` operand may also be a call of a known-bool builtin (`isinstance`,
//! `callable`, `hasattr`, `issubclass`, while no binding shadows it) or of a
//! string predicate method (`startswith`, `isdigit`, ..) on a `str` or `bytes`
//! literal with literal arguments of the same kind. A name or attribute operand
//! or argument is not read, because nothing types it.
//!
//! A bare `assert recv.m(lit, ..)` on a method is credited by [`method`] only
//! when the receiver provably is an instance of the owning class: an inline
//! `Cls(..)` or a local bound once to one (#18687).
//!
//! The credit holds for an edit of a return only when the old value was a
//! `bool` too ([`old_return`]).
//!
//! Anything else — any other non-literal argument, a method on any other
//! receiver, a decorated or re-exported-under-another-name owner, two
//! candidate owners, a `bool` operand the assertion does not pin — stays smoke.

mod every_return;
mod method;
mod old_return;
mod patch_scope;
#[cfg(test)]
mod replaced_owner_tests;

#[cfg(test)]
pub(super) use method::closure_fact_reads;
pub(super) use method::{
    mark_repair_blocked_by_runtime_rewrite, mark_replaced_method_owners, settle_method_receivers,
};

pub(super) use self::old_return::tests_blind_to_it;

use self::every_return::every_return_is_bool;
use super::import_source_module_matches_owner;
use super::module_constants::walk_expr;
use super::module_value::assertion_expression;
use super::parametrize::PythonParametrizeCases;
use super::parametrized_singleton_identity::singleton_identity_equality_gate;
use super::related_tests::related_test_relation;
use super::sink_alignment::{binds_by_walrus, pattern_binds_name};
use super::source_facts::parse_module_result;
use super::{PythonAssertion, PythonBareBoolCall, PythonOracleShape, PythonOwner, PythonTest};
use crate::domain::{OracleKind, OracleStrength, OwnerKind};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::{collections::BTreeMap, path::Path, path::PathBuf};

/// Credit every bare boolean assertion whose callee is a resolved `bool` owner.
pub(super) fn credit_bare_bool_asserts<'a, 'o>(
    tests: &mut [PythonTest],
    owners: impl IntoIterator<Item = &'o PythonOwner, IntoIter: Clone>,
    read_source: impl Fn(&Path) -> Option<&'a str>,
) {
    let owners = owners.into_iter();
    let mut parsed: BTreeMap<PathBuf, Option<(Mod, &'a str)>> = BTreeMap::new();
    let mut kept: BTreeMap<(PathBuf, String, String), bool> = BTreeMap::new();
    let mut checks = method::MethodChecks::default();
    let mut credits: Vec<(usize, usize, bool)> = Vec::new();
    for (test_index, test) in tests.iter().enumerate() {
        for (assertion_index, assertion) in test.assertions.iter().enumerate() {
            let Some(call) = &assertion.bare_bool_call else {
                continue;
            };
            // A name argument is a value only the test's own parametrize rows
            // are shown to supply (#15310); anything else stays smoke.
            if !call.name_arguments.is_empty() && !call.names_settled {
                continue;
            }
            // Only a pin-less reading is re-read: smoke (`assert f(x)`), weak
            // (`f(x) is True`) or an unrecognized helper (`assertIs`). An
            // assertion already read as an exact pin is left alone.
            if assertion.oracle_strength == OracleStrength::Strong {
                continue;
            }
            if let Some(receiver) = &call.receiver {
                let credited = receiver.settled
                    && method::credits_method_call(
                        test,
                        owners.clone(),
                        call,
                        receiver,
                        &read_source,
                        &mut parsed,
                        &mut checks,
                    );
                if credited {
                    credits.push((test_index, assertion_index, call.negated));
                }
                continue;
            }
            let Some(owner) = unique_callee_owner(test, owners.clone(), call) else {
                continue;
            };
            // A patched or locally rebound callee is not the owner under test.
            let keeps_callee = *kept
                .entry((test.file.clone(), call.callee.clone(), owner.name.clone()))
                .or_insert_with(|| {
                    read_source(&test.file).is_some_and(|source| {
                        test_keeps_callee(source, &test.file, &call.callee, &owner.name)
                    })
                });
            if !keeps_callee {
                continue;
            }
            let module = parsed.entry(owner.file.clone()).or_insert_with(|| {
                let source = read_source(&owner.file)?;
                let module = parse_module_result(&owner.file, source).ok()?;
                Some((module, source))
            });
            if let Some((Mod::Module(module), source)) = module
                && owner_returns_bool(&module.body, source, owner, &call.bool_arguments)
            {
                credits.push((test_index, assertion_index, call.negated));
            }
        }
    }
    for (test_index, assertion_index, negated) in credits {
        let assertion = &mut tests[test_index].assertions[assertion_index];
        credit(assertion, negated);
    }
}

/// Mark each bare-bool call of one pytest test whose plain-name arguments are
/// all parametrize values pytest passes the test itself (#15310):
/// `@pytest.mark.parametrize("line", ["#qwe"])` then `assert f(line)` pins the
/// same `bool` that `assert f("#qwe")` pins for each row.
///
/// `cases` are the test's own statically certain pytest parametrize cases
/// (never Hypothesis `@example` rows). A name settles only when every case
/// binds it after the body's own bindings are removed (an assignment, loop
/// target, import, `del`, a nested scope all refuse; so does any `:=` in the
/// function text, which the statement walk never sees) and
/// `takes_value` says pytest passes it directly: a direct argname whose `indirect=` read settled, not a
/// Hypothesis-generated input. Any other name, such as a fixture or a local,
/// leaves the call unsettled and the assertion smoke.
pub(super) fn settle_parametrized_names(
    assertions: &mut [PythonAssertion],
    body: &[Stmt],
    function_text: &str,
    cases: Option<&PythonParametrizeCases>,
    takes_value: impl Fn(&str) -> bool,
) {
    let mut unbound_cases: Option<Option<PythonParametrizeCases>> = None;
    let mut unbound = || {
        unbound_cases
            .get_or_insert_with(|| {
                cases.and_then(|cases| cases.clone().excluding_body_bindings(body))
            })
            .clone()
    };
    for assertion in assertions {
        if cases.is_some_and(|cases| cases.inline_only)
            && let Some(expected) = identity_expected_name(assertion)
        {
            let pinned = takes_value(&expected)
                && !may_walrus_bind(function_text, &expected)
                && unbound().is_some_and(|unbound| binds_bool_none_singletons(&unbound, &expected));
            if pinned {
                pin_parametrized_bool_identity(assertion);
            }
            continue;
        }
        let Some(call) = assertion.bare_bool_call.as_mut() else {
            continue;
        };
        if call.name_arguments.is_empty() {
            continue;
        }
        let unbound = unbound();
        call.names_settled = unbound.as_ref().is_some_and(|unbound| {
            call.name_arguments.iter().all(|name| {
                unbound.binds(name) && takes_value(name) && !may_walrus_bind(function_text, name)
            })
        });
    }
}

/// The name `want` of `assert f(..) is want` (#21441): one `is` between a call
/// that does not read the name and the name itself, in either order.
fn identity_expected_name(assertion: &PythonAssertion) -> Option<String> {
    if assertion.oracle_kind != OracleKind::RelationalCheck || !assertion.gate_text.contains(" is ")
    {
        return None;
    }
    let Expr::Compare(compare) = assertion_expression(assertion)? else {
        return None;
    };
    let ([ast::CmpOp::Is], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let ((Expr::Call(call), Expr::Name(expected)) | (Expr::Name(expected), Expr::Call(call))) =
        (compare.left.as_ref(), right)
    else {
        return None;
    };
    let mut reads_expected = false;
    walk_expr(&Expr::Call(call.clone()), &mut |expr| {
        reads_expected |= matches!(expr, Expr::Name(name) if name.id == expected.id)
            || matches!(expr, Expr::Lambda(_));
    });
    (!reads_expected).then(|| expected.id.to_string())
}

fn binds_bool_none_singletons(cases: &PythonParametrizeCases, name: &str) -> bool {
    cases.binds(name)
        && cases.cases.iter().all(|case| {
            case.get(name)
                .is_some_and(|value| matches!(value.trim(), "True" | "False" | "None"))
        })
}

/// `True`, `False`, and `None` are singletons, so `is` against one of them in
/// every recorded case accepts exactly one result per case, as `is True` does.
fn pin_parametrized_bool_identity(assertion: &mut PythonAssertion) {
    if let Some(gate) = singleton_identity_equality_gate(&assertion.gate_text) {
        assertion.gate_text = gate;
    }
    assertion.oracle_kind = OracleKind::ExactValue;
    assertion.oracle_strength = OracleStrength::Strong;
    if assertion.oracle_shape == PythonOracleShape::BoundaryAssertion {
        assertion.oracle_shape = PythonOracleShape::ExactAssertion;
    }
}

/// Whether a walrus in the test function may bind `name`. Any `:=` the
/// spelled target check cannot pair with a name refuses too: a backslash
/// continuation or a comment may sit between the target and the operator.
fn may_walrus_bind(function_text: &str, name: &str) -> bool {
    binds_by_walrus(function_text, name) || function_text.contains(":=")
}

/// The one function owner the test's call resolves to, by the same relation
/// rules every other related-test consumer uses.
fn unique_callee_owner<'o>(
    test: &PythonTest,
    owners: impl Iterator<Item = &'o PythonOwner>,
    call: &PythonBareBoolCall,
) -> Option<&'o PythonOwner> {
    let import = test
        .imports
        .iter()
        .find(|import| import.alias == call.callee);
    let name = import.map_or(call.callee.as_str(), |import| import.imported.as_str());
    let mut matching = owners
        .filter(|owner| owner.name == name)
        .filter(|owner| related_test_relation(test, owner).is_some())
        // The relation also matches on call text alone; an imported callee must
        // come from the owner's own module, and a bare one from the test's file.
        .filter(|owner| match import {
            Some(import) => import_source_module_matches_owner(import, owner, &test.file),
            None => owner.file == test.file,
        });
    let owner = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::ModuleFunction)
    )
    .then_some(owner)
}

/// Markers of dynamic rebinding that no reading of the test can scope to one
/// name. Textual on purpose: a hit in a comment or string only leaves the
/// assertion smoke. Patching and mocking are not here: [`patch_scope`] reads
/// them against the names they could rebind (#10391).
const DYNAMIC_MARKERS: [&str; 10] = [
    "globals(",
    "locals(",
    "__globals__",
    "vars(",
    "exec(",
    "eval(",
    "__code__",
    "__dict__",
    "sys.modules",
    "importlib",
];

fn may_rebind_dynamically(source: &str, names: &[&str], module: &[Stmt]) -> bool {
    DYNAMIC_MARKERS.iter().any(|marker| source.contains(marker))
        || names.iter().any(|name| binds_by_walrus(source, name))
        || patch_scope::may_patch_names(source, names, module)
}

/// Whether the test file keeps `callee` bound to the one import that brought it
/// in: exactly one binding of the name anywhere in the file (the import itself)
/// and no dynamic rebinding or patching of `callee` or the owner it imports.
/// A file that does not parse is not trusted.
fn test_keeps_callee(source: &str, path: &Path, callee: &str, owner_name: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return false;
    };
    if may_rebind_dynamically(source, &[callee, owner_name], &module.body) {
        return false;
    }
    count_bindings(&module.body, callee) == 1
}

fn credit(assertion: &mut PythonAssertion, negated: bool) {
    let Some(call) = &assertion.bare_bool_call else {
        return;
    };
    // The reported oracle text stays the user's assertion; the gates read the
    // comparison it is equivalent to.
    assertion.gate_text = format!(
        "assert {} == {}",
        call.call_text,
        if negated { "False" } else { "True" }
    );
    assertion.oracle_kind = OracleKind::ExactValue;
    assertion.oracle_strength = OracleStrength::Strong;
    assertion.oracle_shape = PythonOracleShape::ExactAssertion;
}

fn owner_returns_bool(
    module: &[Stmt],
    source: &str,
    owner: &PythonOwner,
    bool_arguments: &[Option<bool>],
) -> bool {
    if !owner.decorators.is_empty() {
        return false;
    }
    let mut definitions = module.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let (Some(function), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    // Dynamic rebinding, then any binding of the name besides the owner's own
    // definition, at any depth (the definition itself is the one allowed).
    if may_rebind_dynamically(source, &[owner.name.as_str()], module)
        || count_bindings(module, &owner.name) != 1
    {
        return false;
    }
    let builtins_kept = builtins_kept(module, source);
    function_returns_bool(function, source, bool_arguments, builtins_kept, false)
}

/// Whether no binding in `module` shadows a builtin predicate the `bool` reading
/// trusts (`isinstance`, `callable`, ..). `count_bindings` reads statement
/// targets only, so any `:=` in the file refuses: a named expression binds in
/// its enclosing scope (`if (callable := fake):`), and the operator's target
/// may sit behind a comment or a backslash continuation.
fn builtins_kept(module: &[Stmt], source: &str) -> bool {
    !source.contains(":=")
        && BOOL_BUILTINS
            .iter()
            .all(|name| count_bindings(module, name) == 0)
}

/// Whether one function definition provably returns a `bool`. `bound_receiver`
/// drops the first parameter (`self`) from the ones an assertion's literals bind.
fn function_returns_bool(
    function: &ast::StmtFunctionDef,
    source: &str,
    bool_arguments: &[Option<bool>],
    builtins_kept: bool,
    bound_receiver: bool,
) -> bool {
    let args = &function.args;
    if args.vararg.is_some() || args.kwarg.is_some() || !function.decorator_list.is_empty() {
        return false;
    }
    // A generator returns a generator object whatever it is annotated with.
    let body_text = source
        .get(usize::from(function.range.start())..usize::from(function.range.end()))
        .unwrap_or("yield");
    if body_text.contains("yield") {
        return false;
    }
    if function.returns.as_deref().is_some_and(
        |annotation| matches!(annotation, Expr::Name(name) if name.id.as_str() == "bool"),
    ) {
        return true;
    }
    let mut parameters: Vec<&str> = args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .map(|arg| arg.def.arg.as_str())
        .collect();
    if bound_receiver {
        if parameters.is_empty() {
            return false;
        }
        parameters.remove(0);
    }
    // A literal the assertion passes says nothing about a parameter the body
    // binds again.
    let rebound = body_text.contains(":=")
        || parameters
            .iter()
            .any(|parameter| count_bindings(&function.body, parameter) != 0);
    let bool_arguments = if rebound { &[] } else { bool_arguments };
    every_return_is_bool(&function.body, &|value| {
        bool_valued(value, &parameters, bool_arguments, builtins_kept)
    })
}

/// How many statements, at any depth including function and class bodies,
/// bind `name`. A star import counts as binding every name.
pub(super) fn count_bindings(body: &[Stmt], name: &str) -> usize {
    body.iter().map(|stmt| stmt_bindings(stmt, name)).sum()
}

fn stmt_bindings(stmt: &Stmt, name: &str) -> usize {
    let target = |target: &Expr| usize::from(names_target(target, name));
    let nested = |body: &[Stmt]| count_bindings(body, name);
    let parameters = |args: &ast::Arguments| {
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|arg| arg.def.arg.as_str())
            .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
            .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
            .filter(|parameter| *parameter == name)
            .count()
    };
    match stmt {
        Stmt::FunctionDef(function) => {
            usize::from(function.name.as_str() == name)
                + parameters(&function.args)
                + nested(&function.body)
        }
        Stmt::AsyncFunctionDef(function) => {
            usize::from(function.name.as_str() == name)
                + parameters(&function.args)
                + nested(&function.body)
        }
        Stmt::ClassDef(class) => usize::from(class.name.as_str() == name) + nested(&class.body),
        Stmt::Assign(assign) => assign.targets.iter().map(target).sum(),
        Stmt::TypeAlias(alias) => target(&alias.name),
        Stmt::AugAssign(assign) => target(&assign.target),
        Stmt::AnnAssign(assign) => target(&assign.target),
        Stmt::Delete(delete) => delete.targets.iter().map(target).sum(),
        Stmt::Import(import) => import
            .names
            .iter()
            .filter(|alias| alias_binds(alias, name))
            .count(),
        Stmt::ImportFrom(import) => import
            .names
            .iter()
            .filter(|alias| alias_binds(alias, name))
            .count(),
        Stmt::For(stmt) => target(&stmt.target) + nested(&stmt.body) + nested(&stmt.orelse),
        Stmt::AsyncFor(stmt) => target(&stmt.target) + nested(&stmt.body) + nested(&stmt.orelse),
        Stmt::While(stmt) => nested(&stmt.body) + nested(&stmt.orelse),
        Stmt::If(stmt) => nested(&stmt.body) + nested(&stmt.orelse),
        Stmt::With(stmt) => {
            stmt.items
                .iter()
                .filter(|item| item.optional_vars.as_deref().is_some_and(names_name(name)))
                .count()
                + nested(&stmt.body)
        }
        Stmt::AsyncWith(stmt) => {
            stmt.items
                .iter()
                .filter(|item| item.optional_vars.as_deref().is_some_and(names_name(name)))
                .count()
                + nested(&stmt.body)
        }
        Stmt::Try(stmt) => try_bindings(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            name,
        ),
        Stmt::TryStar(stmt) => try_bindings(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            name,
        ),
        Stmt::Match(stmt) => stmt
            .cases
            .iter()
            .map(|case| usize::from(pattern_binds_name(&case.pattern, name)) + nested(&case.body))
            .sum(),
        Stmt::Global(global) => {
            usize::from(global.names.iter().any(|bound| bound.as_str() == name))
        }
        Stmt::Nonlocal(nonlocal) => {
            usize::from(nonlocal.names.iter().any(|bound| bound.as_str() == name))
        }
        _ => 0,
    }
}

fn names_name(name: &str) -> impl Fn(&Expr) -> bool + '_ {
    move |target| names_target(target, name)
}

fn try_bindings(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    name: &str,
) -> usize {
    count_bindings(body, name)
        + count_bindings(orelse, name)
        + count_bindings(finalbody, name)
        + handlers
            .iter()
            .map(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                usize::from(
                    handler
                        .name
                        .as_ref()
                        .is_some_and(|bound| bound.as_str() == name),
                ) + count_bindings(&handler.body, name)
            })
            .sum::<usize>()
}

fn names_target(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Name(target) => target.id.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| names_target(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| names_target(elt, name)),
        Expr::Starred(starred) => names_target(&starred.value, name),
        // `module.name = ...` replaces the attribute the import resolved through.
        Expr::Attribute(attribute) => attribute.attr.as_str() == name,
        _ => false,
    }
}

fn alias_binds(alias: &ast::Alias, name: &str) -> bool {
    if alias.name.as_str() == "*" {
        return true;
    }
    let bound = alias.asname.as_ref().map_or_else(
        || alias.name.as_str().split('.').next().unwrap_or(""),
        |asname| asname.as_str(),
    );
    bound == name
}

/// Builtins whose call is a `bool` while the name is not rebound (#18687).
const BOOL_BUILTINS: [&str; 4] = ["isinstance", "callable", "hasattr", "issubclass"];

/// `str` / `bytes` predicate methods that return a `bool`.
const STRING_PREDICATES: [&str; 11] = [
    "startswith",
    "endswith",
    "isdigit",
    "isalpha",
    "isalnum",
    "isspace",
    "islower",
    "isupper",
    "isdecimal",
    "isnumeric",
    "isidentifier",
];

/// Whether `expr` is a `bool` for the literal arguments the assertion passes.
fn bool_valued(
    expr: &Expr,
    parameters: &[&str],
    bool_arguments: &[Option<bool>],
    builtins_kept: bool,
) -> bool {
    match expr {
        Expr::Compare(_) => true,
        Expr::UnaryOp(unary) => unary.op == ast::UnaryOp::Not,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bool(_),
            ..
        }) => true,
        Expr::Call(call) => builtin_bool_call(call, builtins_kept),
        Expr::BoolOp(bool_op) => bool_op.values.iter().all(|operand| {
            bool_valued(operand, parameters, bool_arguments, builtins_kept)
                || bound_bool_parameter(operand, parameters, bool_arguments)
        }),
        _ => false,
    }
}

/// A call of a known-bool builtin, or of a string predicate method on a `str`
/// or `bytes` literal (`"abc".startswith("a")`) whose arguments cannot raise.
///
/// A name or attribute operand is not read: nothing here types it. A parameter
/// holds whatever the assertion passes, so `suffix.startswith("/")` asserted
/// with `123` raises before it returns anything, and `self.at` holds whatever
/// `__init__` or a later write stored (#18687). The same holds on the argument
/// side: `"abc".startswith(prefix)` raises `TypeError` for `prefix = 123`, so
/// `startswith` / `endswith` take one literal of the receiver's kind, or a
/// tuple of them, with no start or end, and every other predicate takes no
/// argument.
fn builtin_bool_call(call: &ast::ExprCall, builtins_kept: bool) -> bool {
    match call.func.as_ref() {
        Expr::Name(name) => builtins_kept && BOOL_BUILTINS.contains(&name.id.as_str()),
        Expr::Attribute(attribute) => {
            let Some(bytes) = text_literal_kind(attribute.value.as_ref()) else {
                return false;
            };
            if !call.keywords.is_empty() || !STRING_PREDICATES.contains(&attribute.attr.as_str()) {
                return false;
            }
            match (attribute.attr.as_str(), call.args.as_slice()) {
                ("startswith" | "endswith", [affix]) => match affix {
                    Expr::Tuple(tuple) => tuple
                        .elts
                        .iter()
                        .all(|element| text_literal_kind(element) == Some(bytes)),
                    single => text_literal_kind(single) == Some(bytes),
                },
                ("startswith" | "endswith", _) => false,
                // `bytes` has no `isdecimal`, `isnumeric` or `isidentifier`.
                ("isdecimal" | "isnumeric" | "isidentifier", _) if bytes => false,
                (_, arguments) => arguments.is_empty(),
            }
        }
        _ => false,
    }
}

/// `Some(true)` for a `bytes` literal, `Some(false)` for a `str` literal.
fn text_literal_kind(expr: &Expr) -> Option<bool> {
    match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(_),
            ..
        }) => Some(false),
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Bytes(_),
            ..
        }) => Some(true),
        _ => None,
    }
}

/// A bare parameter name the assertion binds to a `True`/`False` literal.
fn bound_bool_parameter(
    operand: &Expr,
    parameters: &[&str],
    bool_arguments: &[Option<bool>],
) -> bool {
    let Expr::Name(name) = operand else {
        return false;
    };
    parameters
        .iter()
        .position(|parameter| *parameter == name.id.as_str())
        .and_then(|position| bool_arguments.get(position))
        .is_some_and(Option::is_some)
}
