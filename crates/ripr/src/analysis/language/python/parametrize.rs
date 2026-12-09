//! Literal `@pytest.mark.parametrize` cases for one test function (#4559).
//!
//! A parametrized test calls the owner with argument NAMES (`sign(x)`), so
//! boundary activation (`boundary.rs`) sees no literal input and would keep
//! the oracle verdict. The decorator's argvalues are usually literal and
//! visible, so each generated case is recorded here as argname -> source text.
//!
//! Only shapes whose generated cases are statically certain are recorded:
//!
//! - argnames as a `"a, b"` string or a list/tuple of strings;
//! - argvalues as a list/tuple literal whose rows are tuples/lists of the
//!   argnames' arity (a bare value for a single argname), each optionally
//!   wrapped in `pytest.param(...)`;
//! - stacked decorators combine as their Cartesian product, capped at
//!   [`MAX_PARAMETRIZE_CASES`].
//!
//! Anything else (argvalues named by a variable, `indirect=`, starred rows, a
//! row of the wrong arity, an oversized product) records no cases, and the
//! caller keeps today's unresolved behavior. A case value is kept as source
//! text; the caller decides whether it is a literal.

use super::module_constants::{PythonModuleNames, body_bound_names};
use super::source_utils::text_for_range;
use super::{PythonImport, expr_full_name};
use rustpython_parser::ast::{self, Expr, Ranged};
use std::collections::{BTreeMap, BTreeSet};

/// Product cap for stacked decorators; above it no case is recorded.
const MAX_PARAMETRIZE_CASES: usize = 256;

/// The generated cases of a parametrized test: one map per case from
/// argname to the argvalue's source text.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonParametrizeCases {
    pub(super) cases: Vec<BTreeMap<String, String>>,
}

impl PythonParametrizeCases {
    /// Every argname the parametrize stack binds. Unlike
    /// [`Self::excluding_body_bindings`], body rebinding does not remove a
    /// name: pytest still supplies that parameter, not a fixture.
    pub(super) fn argnames(&self) -> BTreeSet<String> {
        self.cases
            .iter()
            .flat_map(|case| case.keys().cloned())
            .collect()
    }

    /// The cases without the argnames the test body rebinds (an assignment,
    /// a tuple, loop, `with` or `except` target, an import, `del`), so a
    /// rebound name never pairs with its case value; None when the body's
    /// bindings cannot be enumerated or it defines a nested scope.
    pub(super) fn excluding_body_bindings(mut self, body: &[ast::Stmt]) -> Option<Self> {
        let bound = body_bound_names(body)?;
        for case in &mut self.cases {
            case.retain(|name, _| !bound.contains(name));
        }
        Some(self)
    }

    /// Whether `name` is an argname of every recorded case.
    pub(super) fn binds(&self, name: &str) -> bool {
        !self.cases.is_empty() && self.cases.iter().all(|case| case.contains_key(name))
    }
}

/// The parametrize cases of a test's decorators, or None when the test is
/// not parametrized or any parametrize decorator is not statically certain.
pub(super) fn parametrize_cases(
    source: &str,
    decorators: &[Expr],
    scope: ParametrizeScope<'_>,
) -> Option<PythonParametrizeCases> {
    let mut product: Vec<BTreeMap<String, String>> = vec![BTreeMap::new()];
    let mut any = false;
    for decorator in decorators {
        // The same pytest mark the routing read accepts (#10867): a mark
        // that may be another library's `parametrize` records nothing.
        let call = match scope.parametrize_call(decorator) {
            None => continue,
            Some((_, MarkKind::Unsettled)) => return None,
            Some((call, MarkKind::Pytest)) => call,
        };
        any = true;
        let rows = decorator_cases(source, call, scope)?.rows;
        let mut next = Vec::with_capacity(product.len().saturating_mul(rows.len()));
        for base in &product {
            for row in &rows {
                if next.len() >= MAX_PARAMETRIZE_CASES {
                    return None;
                }
                let mut case = base.clone();
                for (name, value) in row {
                    // The same argname in two stacked decorators is a pytest
                    // collection error; record nothing rather than guess.
                    if case.insert(name.clone(), value.clone()).is_some() {
                        return None;
                    }
                }
                next.push(case);
            }
        }
        product = next;
    }
    (any && !product.is_empty()).then_some(PythonParametrizeCases { cases: product })
}

/// How a parametrize argname reaches the test, read from `indirect=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Routing {
    /// pytest passes the value to the test (no `indirect=`, literal
    /// `False`, or a literal string list that omits the name).
    Direct,
    /// Literal `True` or a literal string list naming it: the value goes to
    /// the fixture of that name.
    Routed,
    /// A value the read cannot settle (`indirect=IND`, a computed list, a
    /// non-boolean constant): either may happen (#10685). Also a mark pytest
    /// refuses at collection (`indirect=None`, an `indirect` name the mark
    /// does not parametrize, an argname parametrized twice): the test never
    /// runs, so no reading of its value earns credit (#10867).
    Unsettled,
}

/// The names a test's parametrize decorators may lean on (#10685): the
/// imports in effect where the test is defined, the module's never-rebound
/// names and `NAME = <value>` bindings, and the names the enclosing class
/// body binds (empty at module scope; a class body is looked up before the
/// module).
#[derive(Clone, Copy)]
pub(super) struct ParametrizeScope<'a> {
    pub(super) imports: &'a [PythonImport],
    pub(super) module_values: &'a PythonModuleNames<'a>,
    pub(super) class_names: &'a [String],
    /// The enclosing class body binds names the walk cannot enumerate.
    pub(super) class_opaque: bool,
}

impl<'a> ParametrizeScope<'a> {
    /// The module value a bare name in a decorator evaluates to: bound once,
    /// before the decorator runs, and not shadowed by the class body.
    fn module_value(&self, name: &str, use_offset: usize) -> Option<&'a Expr> {
        if self.class_shadows(name) {
            return None;
        }
        self.module_values
            .values
            .iter()
            .find(|value| value.name == name && value.offset < use_offset)
            .map(|value| value.value)
    }

    /// The enclosing class body binds `name` (or binds names the walk
    /// cannot enumerate), so it is looked up there, not in the module.
    fn class_shadows(&self, name: &str) -> bool {
        self.class_opaque || self.class_names.iter().any(|bound| bound == name)
    }

    /// `expr` with one bare-name indirection read through the module.
    fn resolve<'e>(&self, expr: &'e Expr) -> &'e Expr
    where
        'a: 'e,
    {
        match expr {
            Expr::Name(name) => self
                .module_value(name.id.as_str(), usize::from(name.range.start()))
                .unwrap_or(expr),
            _ => expr,
        }
    }

    /// [`Self::resolve`] for argnames and `indirect`, which pytest reads
    /// when the decorator runs: a module list (or other mutable display)
    /// may have changed by then (`IND = []; IND.append("q")`), so only a
    /// constant or a tuple is read through the name.
    fn resolve_value<'e>(&self, expr: &'e Expr) -> &'e Expr
    where
        'a: 'e,
    {
        match self.resolve(expr) {
            value @ (Expr::Constant(_) | Expr::Tuple(_)) => value,
            _ => expr,
        }
    }

    /// Whether `func` names the requested pytest callable. A root an import
    /// binds (`import pytest as pt`, `from pytest import mark as m`)
    /// resolves through it when the module binds the root only there and
    /// the class body does not rebind it; a module alias of the callee
    /// (`parametrize = pytest.mark.parametrize`) reads through once. A root
    /// no import binds keeps the canonical spellings
    /// accepted for the requested pytest callable.
    fn pytest_kind(&self, func: &Expr, qualified: &str, short: &str) -> Option<MarkKind> {
        let func = self.resolve(func);
        if !matches!(func, Expr::Name(_) | Expr::Attribute(_)) {
            return None;
        }
        let name = expr_full_name(func)?;
        let canonical = name == qualified || name == short;
        // A spelling pytest's own mark could have, whose root the read
        // cannot pin: its argnames still count toward the fixture limit
        // and make no fixture edge.
        let unsettled = canonical.then_some(MarkKind::Unsettled);
        let (root, tail) = name.split_once('.').unwrap_or((name.as_str(), ""));
        if self.class_shadows(root) {
            return unsettled;
        }
        let Some(import) = self
            .imports
            .iter()
            .rev()
            .find(|import| import.alias == root)
        else {
            return canonical.then_some(MarkKind::Pytest);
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
        if resolved != qualified {
            return unsettled;
        }
        if self.module_values.holds(root) {
            Some(MarkKind::Pytest)
        } else {
            Some(MarkKind::Unsettled)
        }
    }

    /// The pytest parametrize call a decorator applies, and how certain
    /// the read is: the decorator itself, or the call a module name holds
    /// (`cases = pytest.mark.parametrize(...)`; `@cases`).
    fn parametrize_call<'e>(&self, decorator: &'e Expr) -> Option<(&'e ast::ExprCall, MarkKind)>
    where
        'a: 'e,
    {
        match self.resolve(decorator) {
            Expr::Call(call) => Some((
                call,
                self.pytest_kind(&call.func, "pytest.mark.parametrize", "mark.parametrize")?,
            )),
            _ => None,
        }
    }
}

/// Whether a parametrize decorator is pytest's own mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkKind {
    Pytest,
    /// It may be pytest's mark or another `parametrize`: every argname is
    /// [`Routing::Unsettled`].
    Unsettled,
}

/// Whether any decorator applies pytest's parametrize through an alias or a
/// module name that the spelling check in `is_parametrized` cannot see.
pub(super) fn applies_parametrize(decorators: &[Expr], scope: ParametrizeScope<'_>) -> bool {
    decorators
        .iter()
        .any(|decorator| scope.parametrize_call(decorator).is_some())
}

/// Each argname of the test's pytest parametrize decorators with its
/// routing, read syntactically and independent of the literal-cases parser
/// (which gives up on variable argvalues, `pytest.param(marks=...)`, large
/// products and any `indirect=`).
fn argname_routings(decorators: &[Expr], scope: ParametrizeScope<'_>) -> Vec<(String, Routing)> {
    read_marks(decorators, scope).0
}

/// Whether the test's own pytest parametrize decorators fail collection
/// (#10867): pytest then runs none of its cases, so the test lends no
/// credit at all, through its assertions or any fixture.
pub(super) fn collection_error(decorators: &[Expr], scope: ParametrizeScope<'_>) -> bool {
    read_marks(decorators, scope).1
}

/// The argname routings and whether any mark fails collection. One refused
/// mark makes every argname of the test unsettled, a healthy sibling mark's
/// routed fixture included: the test never runs.
fn read_marks(decorators: &[Expr], scope: ParametrizeScope<'_>) -> (Vec<(String, Routing)>, bool) {
    let mut found = Vec::new();
    let mut refused_any = false;
    let mut pytest_names = Vec::new();
    for decorator in decorators {
        let Some((call, kind)) = scope.parametrize_call(decorator) else {
            continue;
        };
        let mut argnames = call.args.first();
        // `indirect` is the third positional parameter of
        // `parametrize(argnames, argvalues, indirect, ids, scope)`.
        let mut indirect = call.args.get(2);
        // A `*args` or `**kwargs` splat may carry `indirect` unseen.
        let mut splat = call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)));
        for keyword in &call.keywords {
            match keyword.arg.as_ref().map(|arg| arg.as_str()) {
                Some("argnames") => argnames = Some(&keyword.value),
                Some("indirect") => indirect = Some(&keyword.value),
                None => splat = true,
                _ => {}
            }
        }
        let Some((names, _)) = argnames.and_then(|expr| argnames_list(scope.resolve_value(expr)))
        else {
            continue;
        };
        let indirect = indirect.map(|value| scope.resolve_value(value));
        // pytest refuses `indirect=None` and a literal list naming a name
        // the mark does not parametrize.
        // Only pytest's own mark can fail pytest collection; a mark that may
        // be another library's leaves its argnames unsettled, nothing more.
        let pytest_mark = kind == MarkKind::Pytest;
        let refused = pytest_mark
            && indirect.is_some_and(|value| {
                matches!(value, Expr::Constant(constant) if constant.value == ast::Constant::None)
                    || names_unknown_indirect(value, &names)
            });
        refused_any |= refused;
        for name in &names {
            let routing = if splat || refused || kind == MarkKind::Unsettled {
                Routing::Unsettled
            } else {
                indirect.map_or(Routing::Direct, |value| indirect_routing(value, name))
            };
            found.push((name.clone(), routing));
            if pytest_mark {
                pytest_names.push(name.clone());
            }
        }
    }
    // "duplicate parametrization of 'q'" is a collection error too.
    refused_any |= has_duplicate(pytest_names.iter().map(String::as_str));
    if refused_any {
        for (_, routing) in &mut found {
            *routing = Routing::Unsettled;
        }
    }
    (found, refused_any)
}

/// Every argname pytest's own parametrize marks on the test name, repeats
/// kept, so a caller combining class and method marks can see a name
/// parametrized twice (#10867). A mark that may be another library's is
/// left out: pytest never sees its names.
pub(super) fn parametrize_argnames(
    decorators: &[Expr],
    scope: ParametrizeScope<'_>,
) -> Vec<String> {
    let mut names = Vec::new();
    for decorator in decorators {
        let Some((call, MarkKind::Pytest)) = scope.parametrize_call(decorator) else {
            continue;
        };
        let argnames = call
            .keywords
            .iter()
            .find(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_some_and(|arg| arg.as_str() == "argnames")
            })
            .map(|keyword| &keyword.value)
            .or_else(|| call.args.first());
        if let Some((found, _)) = argnames.and_then(|expr| argnames_list(scope.resolve_value(expr)))
        {
            names.extend(found);
        }
    }
    names
}

/// Whether any name repeats.
pub(super) fn has_duplicate<'n>(names: impl IntoIterator<Item = &'n str>) -> bool {
    let mut seen = BTreeSet::new();
    names.into_iter().any(|name| !seen.insert(name))
}

/// A literal `indirect` list naming something the mark does not
/// parametrize: pytest stops with "indirect fixture 'x' doesn't exist".
fn names_unknown_indirect(value: &Expr, names: &[String]) -> bool {
    let elements = match value {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return false,
    };
    string_elements(elements).is_some_and(|listed| listed.iter().any(|item| !names.contains(item)))
}

/// Argnames not definitely routed to a fixture. They are never resolved as
/// fixtures, so a fixture of the same name makes no `fixture_owner_call`
/// edge unless `indirect=` literally routes to it (RIPR-SPEC-0028).
pub(super) fn direct_argnames(decorators: &[Expr], scope: ParametrizeScope<'_>) -> Vec<String> {
    argname_routings(decorators, scope)
        .into_iter()
        .filter(|(_, routing)| *routing != Routing::Routed)
        .map(|(name, _)| name)
        .collect()
}

/// Argnames whose `indirect=` value the read cannot settle. pytest may pass
/// them through a fixture that changes the value, so they still count
/// toward `unresolved_pytest_fixture` (RIPR-SPEC-0238 L8, #10685).
pub(super) fn unsettled_indirect_argnames(
    decorators: &[Expr],
    scope: ParametrizeScope<'_>,
) -> Vec<String> {
    argname_routings(decorators, scope)
        .into_iter()
        .filter(|(_, routing)| *routing == Routing::Unsettled)
        .map(|(name, _)| name)
        .collect()
}

fn indirect_routing(value: &Expr, name: &str) -> Routing {
    let listed = |elements: &[Expr]| match string_elements(elements) {
        Some(names) if names.iter().any(|listed| listed == name) => Routing::Routed,
        Some(_) => Routing::Direct,
        None => Routing::Unsettled,
    };
    match value {
        Expr::Constant(constant) => match constant.value {
            ast::Constant::Bool(true) => Routing::Routed,
            ast::Constant::Bool(false) => Routing::Direct,
            // "expected Sequence or boolean for indirect, got NoneType".
            _ => Routing::Unsettled,
        },
        Expr::List(list) => listed(&list.elts),
        Expr::Tuple(tuple) => listed(&tuple.elts),
        _ => Routing::Unsettled,
    }
}

/// The rows of one `parametrize(argnames, argvalues, ...)` call that run.
struct DecoratorCases {
    rows: Vec<Vec<(String, String)>>,
    /// Rows left out because an unconditional `pytest.mark.skip` on their
    /// `pytest.param` keeps them from running.
    skipped: usize,
}

/// Whether one of the test's own pytest parametrize decorators skips every
/// row it lists (`pytest.param(..., marks=pytest.mark.skip)` on each), so
/// pytest reports only skips and the body never runs (#17845).
pub(super) fn every_row_skipped(
    source: &str,
    decorators: &[Expr],
    scope: ParametrizeScope<'_>,
) -> bool {
    decorators.iter().any(|decorator| {
        matches!(scope.parametrize_call(decorator), Some((call, MarkKind::Pytest))
            if decorator_cases(source, call, scope)
                .is_some_and(|cases| cases.rows.is_empty() && cases.skipped > 0))
    })
}

/// The cases of one `parametrize(argnames, argvalues, ...)` call.
fn decorator_cases(
    source: &str,
    call: &ast::ExprCall,
    scope: ParametrizeScope<'_>,
) -> Option<DecoratorCases> {
    // A third positional argument is `indirect`; a splat may hide one.
    if call.args.len() > 2 || call.args.iter().any(|arg| matches!(arg, Expr::Starred(_))) {
        return None;
    }
    let mut argnames = call.args.first();
    let mut argvalues = call.args.get(1);
    for keyword in &call.keywords {
        match keyword.arg.as_ref().map(|arg| arg.as_str()) {
            Some("argnames") => argnames = Some(&keyword.value),
            Some("argvalues") => argvalues = Some(&keyword.value),
            // `indirect=` routes values to fixtures, not to the test's
            // parameters.
            Some("indirect") | None => return None,
            Some(_) => {}
        }
    }
    let (names, bare_single) = argnames_list(argnames?)?;
    let rows = match argvalues? {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return None,
    };
    let mut cases = DecoratorCases {
        rows: Vec::with_capacity(rows.len()),
        skipped: 0,
    };
    for row in rows {
        match row_values(row, names.len(), bare_single, scope)? {
            RowRead::NeverRuns => cases.skipped += 1,
            RowRead::Values(values) => cases.rows.push(
                names
                    .iter()
                    .cloned()
                    .zip(
                        values
                            .iter()
                            .map(|value| text_for_range(source, value.range()).trim().to_string()),
                    )
                    .collect(),
            ),
        }
    }
    Some(cases)
}

/// The argnames, and whether a single-name row is a bare value. pytest
/// unpacks rows as tuples unless argnames is a string naming exactly one
/// parameter (`"x"` takes `[1, 2]`; `("x",)` takes `[(1,), (2,)]`).
fn argnames_list(expr: &Expr) -> Option<(Vec<String>, bool)> {
    let is_string =
        matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_)));
    let names: Vec<String> = match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => text
                .split(',')
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect(),
            _ => return None,
        },
        Expr::List(list) => string_elements(&list.elts)?,
        Expr::Tuple(tuple) => string_elements(&tuple.elts)?,
        _ => return None,
    };
    let bare_single = is_string && names.len() == 1;
    (!names.is_empty()).then_some((names, bare_single))
}

fn string_elements(elements: &[Expr]) -> Option<Vec<String>> {
    elements
        .iter()
        .map(|element| match element {
            Expr::Constant(constant) => match &constant.value {
                ast::Constant::Str(text) => Some(text.trim().to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Python evaluates every case ID while importing the test module. An
/// unread ID in just one row can therefore prevent even a sibling test
/// from collecting. Pytest accepts string IDs and None.
pub(super) fn unresolved_case_id(decorators: &[Expr], scope: ParametrizeScope<'_>) -> bool {
    decorators.iter().any(|decorator| {
        let Some((call, MarkKind::Pytest)) = scope.parametrize_call(decorator) else {
            return false;
        };
        let values = call.args.get(1).or_else(|| {
            call.keywords
                .iter()
                .find(|kw| kw.arg.as_deref() == Some("argvalues"))
                .map(|kw| &kw.value)
        });
        let rows = match values {
            Some(Expr::List(list)) => &list.elts,
            Some(Expr::Tuple(tuple)) => &tuple.elts,
            _ => return false,
        };
        rows.iter().any(|row| nested_unread_case_id(row, scope))
    })
}

// Python evaluates nested tuple and list displays before passing them to
// pytest. Only the outer row is a parameter set, but any nested ID can raise.
fn nested_unread_case_id(expr: &Expr, scope: ParametrizeScope<'_>) -> bool {
    match expr {
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|item| nested_unread_case_id(item, scope)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|item| nested_unread_case_id(item, scope)),
        _ => param_row_call(expr, scope).is_some_and(|row| {
            unread_case_id(row, scope)
                || row
                    .args
                    .iter()
                    .any(|item| nested_unread_case_id(item, scope))
        }),
    }
}

fn param_row_call<'a>(row: &'a Expr, scope: ParametrizeScope<'_>) -> Option<&'a ast::ExprCall> {
    let Expr::Call(call) = row else { return None };
    let name = expr_full_name(scope.resolve(&call.func))?;
    let root = name.split('.').next()?;
    // A project helper can also be called param. Its ID contract is unknown.
    if scope.module_values.binds(root) && !scope.imports.iter().any(|import| import.alias == root) {
        return None;
    }
    (scope.pytest_kind(&call.func, "pytest.param", "param") == Some(MarkKind::Pytest))
        .then_some(call)
}

fn unread_case_id(row: &ast::ExprCall, scope: ParametrizeScope<'_>) -> bool {
    row.keywords.iter().any(|keyword| {
        if keyword.arg.as_deref() != Some("id") {
            return false;
        }
        let value = scope.resolve(&keyword.value);
        match value {
            Expr::Constant(c) => !matches!(c.value, ast::Constant::Str(_) | ast::Constant::None),
            Expr::Tuple(_) | Expr::List(_) | Expr::Dict(_) | Expr::Set(_) => true,
            _ => super::call_failure::evaluation_fails(value, &|name, called| {
                !scope.class_shadows(name)
                    && (scope
                        .module_values
                        .absent_at(name, usize::from(value.range().start()))
                        || (called
                            && scope
                                .module_value(name, usize::from(value.range().start()))
                                .is_some_and(|v| matches!(v, Expr::Constant(_)))))
            }),
        }
    })
}

/// One argvalues row as pytest generates it.
enum RowRead<'a> {
    /// The row runs with these values.
    Values(Vec<&'a Expr>),
    /// An unconditional `pytest.mark.skip` on the row's `pytest.param`
    /// keeps the case from running, so it is not an observed input.
    NeverRuns,
}

/// Whether a `marks=` value provably carries pytest's unconditional skip:
/// `pytest.mark.skip`, `pytest.mark.skip(...)`, or a list or tuple holding
/// one. `skipif` and `xfail` are not read: a condition is evaluated at
/// collection, and an xfail row still runs.
fn marks_skip_unconditionally(marks: &Expr, scope: ParametrizeScope<'_>) -> bool {
    let is_skip = |mark: &Expr| {
        let func = match mark {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        scope.pytest_kind(func, "pytest.mark.skip", "mark.skip") == Some(MarkKind::Pytest)
    };
    match marks {
        Expr::List(list) => list.elts.iter().any(is_skip),
        Expr::Tuple(tuple) => tuple.elts.iter().any(is_skip),
        mark => is_skip(mark),
    }
}

/// The values of one argvalues row, unwrapping `pytest.param(...)`. A
/// `pytest.param` whose `marks=` is an unconditional `pytest.mark.skip`
/// never runs (#17845). Any other keyword but `id=` (`marks=` with `skipif`
/// or `xfail`) may or may not run as a passing case, so it records nothing.
fn row_values<'a>(
    row: &'a Expr,
    arity: usize,
    bare_single: bool,
    scope: ParametrizeScope<'_>,
) -> Option<RowRead<'a>> {
    if let Some(call) = param_row_call(row, scope) {
        if unread_case_id(call, scope)
            || call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
            || call.args.len() != arity
        {
            return None;
        }
        let mut skipped = false;
        for keyword in &call.keywords {
            match keyword.arg.as_ref().map(|arg| arg.as_str()) {
                Some("id") => {}
                Some("marks") if marks_skip_unconditionally(&keyword.value, scope) => {
                    skipped = true;
                }
                _ => return None,
            }
        }
        return Some(if skipped {
            RowRead::NeverRuns
        } else {
            RowRead::Values(call.args.iter().collect())
        });
    }
    if bare_single {
        return (!matches!(row, Expr::Starred(_))).then(|| RowRead::Values(vec![row]));
    }
    let elements = match row {
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::List(list) => &list.elts,
        _ => return None,
    };
    if elements
        .iter()
        .any(|element| matches!(element, Expr::Starred(_)))
    {
        return None;
    }
    (elements.len() == arity).then(|| RowRead::Values(elements.iter().collect()))
}

#[cfg(test)]
mod tests;
