//! Tests that reach a changed function through a function that only hands its
//! arguments on, in the shapes `caller_rows.rs` does not read (#21491): the
//! forwarder stands in another project file, names or passes its parameters
//! its own way, or the test stores its result or calls it through its module.
//!
//! ```python
//! # app.py
//! from core import fee
//! def run(amount): return fee(amount)
//! # test_app.py
//! def test_run():
//!     got = run(5)
//!     assert got == "few"
//! ```
//!
//! A literal the forwarder adds (`return fee(amount, 3)`) is an input of the
//! parameter it goes to (#22645).
//!
//! The reading is closed. The test body holds only statements that certainly
//! run, and every mention of the forwarder is a call whose result is compared
//! with a literal, directly or by way of a local of the same block, or a call
//! that is the whole body of `pytest.raises(..., match=...)`. So each input
//! read from the test is one whose answer the test pins. Everything else
//! supplies no input and leaves the earlier reading in place.

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::exception_variant::identifier_count;
use super::module_constants::{visit_exprs_in_statements, walk_expr};
use super::module_parse::parse_module_shared;
use super::no_behavior::call_arglists_with_offsets;
use super::owner_result_field::dedent;
use super::owner_substitution::body_replaces_owner;
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, contains_call_name, cross_module_owner_binding,
    helper_owner_is_unique_top_level_function, module_bindings_enumerated, owner_module_callees,
};
use super::static_limits::test_has_mocked_module;
use super::test_activation::activation_control;
use super::{PythonOwner, PythonTest};
use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
use crate::domain::OracleStrength;
use rustpython_parser::ast::{self, CmpOp, Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// The function a test calls in the changed function's place.
#[derive(Clone, Copy, Debug)]
pub(super) struct PythonForwarder<'a> {
    pub(super) owner: &'a PythonOwner,
    /// The test's calls were read by this module, which knows the names its
    /// imports give the forwarder; otherwise by `caller_rows.rs`.
    pub(super) by_import: bool,
}

impl PythonForwarder<'_> {
    /// The names `test` calls the forwarder by.
    pub(super) fn call_names(&self, test: &PythonTest) -> Vec<String> {
        if self.by_import {
            owner_module_callees(test, self.owner)
        } else {
            super::caller_rows::forwarder_call_names(&self.owner.name, test)
        }
    }
}

/// The tests this module reads, as candidates whose calls of the forwarder
/// are read as calls of `owner`.
///
/// Both functions are the one definition of their name in their file, which
/// nothing there rebinds, every binding of both files is known (a star import
/// may replace either name), and an import between them is exact
/// ([`cross_module_owner_binding`]). A test that patches anything, stores
/// into either function, or runs under a fixture or setup hook that may patch
/// is not read. A stand-in that an imported helper, a base class or
/// production code installs is not seen.
pub(super) fn imported_forwarder_candidates<'a>(
    owner: &PythonOwner,
    owners: &'a [PythonOwner],
    all_tests: &'a [PythonTest],
    focus: &PythonAssertionFocus,
) -> Vec<PythonRelatedCandidate<'a>> {
    if !module_bindings_enumerated(owner)
        || !helper_owner_is_unique_top_level_function(owner, owners)
    {
        return Vec::new();
    }
    let hands_on = |caller: &PythonOwner| {
        module_bindings_enumerated(caller)
            && caller.term_facts.forwards_to().is_some_and(|call| {
                let binding = if caller.file == owner.file {
                    Some(owner.name.as_str())
                } else {
                    cross_module_owner_binding(caller, owner, owners)
                };
                binding == Some(call.callee.as_str())
                    && parameters_forwarded(caller, owner, call.positional)
                    && helper_owner_is_unique_top_level_function(caller, owners)
            })
    };
    let mut found = Vec::new();
    for forwarder in owners.iter().filter(|caller| hands_on(caller)) {
        found.extend(
            all_tests
                .iter()
                .filter(|test| {
                    may_name(test, &forwarder.name)
                        && runs_as_written(test, owner, forwarder)
                        && pins_every_call(test, forwarder, focus)
                })
                .map(|test| PythonRelatedCandidate {
                    test,
                    relation: PythonRelationKind::SyntacticCall,
                    forwarder: Some(PythonForwarder {
                        owner: forwarder,
                        by_import: true,
                    }),
                }),
        );
    }
    found
}

/// `evidence` read again with the calls of `forwarded` as calls of the
/// changed function, where `is_gap` says that the related tests alone leave a
/// gap.
///
/// The plain forwarders of `caller_rows.rs` come first, and what they settle
/// stands. The calls this module reads settle the rest, unless they
/// `tell_nothing`: each gets one answer from the old line and the new one.
pub(super) fn read_with_forwarded<'a, E>(
    evidence: E,
    related: &[PythonRelatedCandidate<'a>],
    forwarded: Vec<PythonRelatedCandidate<'a>>,
    read: impl Fn(&[PythonRelatedCandidate<'_>]) -> E,
    is_gap: impl Fn(&E) -> bool,
    tell_nothing: impl Fn(&[PythonRelatedCandidate<'_>]) -> bool,
) -> E {
    let (imported, plain): (Vec<_>, Vec<_>) = forwarded.into_iter().partition(|candidate| {
        candidate
            .forwarder
            .is_some_and(|forwarder| forwarder.by_import)
    });
    let mut candidates = related.to_vec();
    let mut evidence = evidence;
    if !plain.is_empty() {
        candidates.extend(plain);
        evidence = read(&candidates);
    }
    if imported.is_empty() || !is_gap(&evidence) {
        return evidence;
    }
    candidates.extend(imported.iter().copied());
    let wider = read(&candidates);
    if !is_gap(&wider) && tell_nothing(&imported) {
        evidence
    } else {
        wider
    }
}

/// A cheap first look: most tests of a project never mention the forwarder.
fn may_name(test: &PythonTest, name: &str) -> bool {
    test.body_text.contains(name)
        || test
            .imports
            .iter()
            .any(|import| import.imported == name && test.body_text.contains(&import.alias))
}

/// Whether the test certainly runs, and its calls run the two functions.
fn runs_as_written(test: &PythonTest, owner: &PythonOwner, forwarder: &PythonOwner) -> bool {
    // `run.__globals__["fee"] = ...`, `vars(core)["fee"] = ...`
    let reaches_inside = test.body_text.contains(".__") || test.body_text.contains("vars(");
    // `app.fee = ...` in any form, anywhere in the test's file: in a helper
    // it calls, or in an earlier test that never puts the function back.
    let stored = test.constant_rebinding.attributes.iter().any(|attribute| {
        *attribute == owner.name
            || *attribute == forwarder.name
            || forwarder
                .term_facts
                .forwards_to()
                .is_some_and(|call| *attribute == call.callee)
    });
    !reaches_inside
        && !stored
        && activation_control(test).is_none()
        && !test_has_mocked_module(test)
        && !test.constant_rebinding.fixture_substitution
        // `old, app.fee = app.fee, stand_in` in a fixture or setup hook: only
        // the syntax read sees such a store.
        && test.constant_rebinding.around_stores.indirect.is_empty()
        && !body_replaces_owner(test, owner)
        && !body_replaces_owner(test, forwarder)
}

/// Whether `caller` hands its parameters on as the owner's first ones, plain
/// and without defaults, and the owner's other parameters have defaults. A
/// parameter may have a name of its own (`run(n)` returning `fee(n)`), but
/// not the name of another owner parameter. One passed by keyword must have the
/// owner's name: `fee(n=n)` leaves `size` at its default when `fee` takes
/// `**extras`. A literal it adds goes to one of those other parameters
/// ([`fixed_arguments`]).
fn parameters_forwarded(caller: &PythonOwner, owner: &PythonOwner, positional: usize) -> bool {
    let Some(fixed) = fixed_arguments(caller, owner) else {
        return false;
    };
    caller.parameters.len() <= owner.parameters.len()
        && caller
            .parameters
            .iter()
            .zip(&owner.parameters)
            .enumerate()
            .all(|(index, (forwarded, received))| {
                forwarded.default.is_none()
                    && !forwarded.keyword_only
                    && !forwarded.positional_only
                    && (forwarded.name == received.name
                        || (index < positional
                            && !owner
                                .parameters
                                .iter()
                                .any(|parameter| parameter.name == forwarded.name)))
                    && !received.keyword_only
                    && !received.positional_only
            })
        // An owner parameter the forwarder does not pass takes its default.
        && owner.parameters[caller.parameters.len()..]
            .iter()
            .enumerate()
            .all(|(index, parameter)| {
                parameter.default.is_some()
                    || fixed
                        .iter()
                        .any(|(at, _)| *at == caller.parameters.len() + index)
            })
}

/// The literals `caller` adds to the parameters it hands on (`fee(size, 3)`),
/// each with the index of the owner parameter it goes to (#22645). `None` when
/// one has no parameter of its own: the call then raises.
pub(super) fn fixed_arguments<'c>(
    caller: &'c PythonOwner,
    owner: &PythonOwner,
) -> Option<Vec<(usize, &'c str)>> {
    let mut found: Vec<(usize, &str)> = Vec::new();
    for argument in &caller.term_facts.forwards_to()?.fixed {
        let at = match &argument.name {
            Some(name) => owner
                .parameters
                .iter()
                .position(|parameter| parameter.name == *name)?,
            None => argument.at,
        };
        let parameter = owner.parameters.get(at)?;
        if at < caller.parameters.len()
            || parameter.positional_only
            || (parameter.keyword_only && argument.name.is_none())
            || found.iter().any(|(known, _)| *known == at)
        {
            return None;
        }
        found.push((at, argument.value.as_str()));
    }
    Some(found)
}

/// The owner as a call of `forwarder` binds it: under the parameter names
/// `forwarder` gives it, and with the literals it adds as defaults. `None`
/// when both are the owner's own.
pub(super) fn owner_named_as(owner: &PythonOwner, forwarder: &PythonOwner) -> Option<PythonOwner> {
    let pairs = || forwarder.parameters.iter().zip(&owner.parameters);
    let fixed = fixed_arguments(forwarder, owner).unwrap_or_default();
    if fixed.is_empty() && pairs().all(|(forwarded, received)| forwarded.name == received.name) {
        return None;
    }
    let mut named = owner.clone();
    for (parameter, forwarded) in named.parameters.iter_mut().zip(&forwarder.parameters) {
        parameter.name.clone_from(&forwarded.name);
    }
    for (at, value) in fixed {
        if let Some(parameter) = named.parameters.get_mut(at) {
            parameter.default = Some(value.to_string());
        }
    }
    Some(named)
}

/// Whether the test reaches `forwarder` only by imports whose names nothing
/// else binds, every call of it is pinned ([`Pins`]), and the selected
/// assertion among those that read a call is strong.
fn pins_every_call(
    test: &PythonTest,
    forwarder: &PythonOwner,
    focus: &PythonAssertionFocus,
) -> bool {
    let names = owner_module_callees(test, forwarder);
    let imported = names.iter().all(|name| {
        let root = name.split('.').next().unwrap_or(name);
        !test.constant_rebinding.rebinds(root)
    });
    if names.is_empty() || !imported {
        return false;
    }
    let text = dedent(&test.body_text);
    let Ok(parsed) = parse_module_shared(&test.file, &text) else {
        return false;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return false;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return false;
    };
    let mut pins = Pins {
        names: &names,
        known: literal_arguments(test),
        targets: BTreeMap::new(),
        calls: 0,
        reads: BTreeMap::new(),
    };
    let arguments = pins.known.clone();
    if !pins.block(&function.body) {
        return false;
    }
    // A name read as a literal or as a result holds nothing else: no
    // assignment, `with ... as`, walrus or import in the body binds it too,
    // and nothing stores into the literal or calls a method of it.
    let bound = bindings(&function.body);
    let times = |name: &String| bound.get(name).copied().unwrap_or(0);
    if arguments.iter().any(|name| times(name) > 0)
        || pins
            .targets
            .iter()
            .any(|(name, loops)| times(name) != *loops)
        || pins.reads.keys().any(|local| times(local) != 1)
        || changes_in_place(&function.body, |name| {
            arguments.contains(name) || pins.targets.contains_key(name)
        })
    {
        return false;
    }
    // Every mention of the forwarder is a pinned call, and every mention of a
    // local that holds a result is its binding or a pinned comparison.
    let mut mentions = 0;
    let mut locals: BTreeMap<&str, usize> =
        pins.reads.keys().map(|local| (local.as_str(), 0)).collect();
    visit_exprs_in_statements(&function.body, &mut |part| {
        mentions += usize::from(pins.names_forwarder(part));
        if let Expr::Name(name) = part
            && let Some(count) = locals.get_mut(name.id.as_str())
        {
            *count += 1;
        }
    });
    // The rows are read from the text: a call spelled in a string would be
    // one more of them.
    let spelled: usize = names
        .iter()
        .map(|name| call_arglists_with_offsets(&test.body_text, name, false).len())
        .sum();
    if pins.calls == 0
        || pins.calls != mentions
        || pins.calls != spelled
        || pins
            .reads
            .iter()
            .any(|(local, reads)| *reads == 0 || locals.get(local.as_str()) != Some(&(reads + 1)))
    {
        return false;
    }
    let observing: Vec<_> = test
        .assertions
        .iter()
        .filter(|assertion| {
            names
                .iter()
                .any(|name| contains_call_name(&assertion.gate_text, name))
                || pins
                    .reads
                    .keys()
                    .any(|local| identifier_count(&assertion.gate_text, local) > 0)
        })
        .cloned()
        .collect();
    select_relevant_assertion(&observing, Some(focus))
        .assertion()
        .is_some_and(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank())
}

/// The parametrize arguments whose every value is a literal.
fn literal_arguments(test: &PythonTest) -> BTreeSet<String> {
    let Some(parametrize) = &test.parametrize else {
        return BTreeSet::new();
    };
    let literal = |text: &String| {
        matches!(
            parse(text, Mode::Expression, "<parametrize-value>"),
            Ok(Mod::Expression(value)) if is_literal(&value.body, &BTreeSet::new())
        )
    };
    parametrize
        .argnames()
        .into_iter()
        .filter(|name| {
            parametrize
                .cases
                .iter()
                .all(|case| case.get(name).is_some_and(literal))
        })
        .collect()
}

/// A constant, a signed number or a display of them, or a name in `known`.
fn is_literal(expression: &Expr, known: &BTreeSet<String>) -> bool {
    let all = |items: &[Expr]| items.iter().all(|item| is_literal(item, known));
    match expression {
        Expr::Constant(_) => true,
        Expr::Name(name) => known.contains(name.id.as_str()),
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(unary.operand.as_ref(), Expr::Constant(_))
        }
        Expr::List(list) => all(&list.elts),
        Expr::Tuple(tuple) => all(&tuple.elts),
        Expr::Set(set) => all(&set.elts),
        Expr::Dict(dict) => {
            all(&dict.values)
                && dict
                    .keys
                    .iter()
                    .all(|key| key.as_ref().is_some_and(|key| is_literal(key, known)))
        }
        _ => false,
    }
}

/// What a test body checks of the forwarder's results.
struct Pins<'n> {
    names: &'n [String],
    /// Names that hold literals: parametrize arguments and loop targets.
    known: BTreeSet<String>,
    /// The loop targets read as literals, with the loops that bind each.
    targets: BTreeMap<String, usize>,
    /// The calls whose result a statement pins or a local holds.
    calls: usize,
    /// The locals that hold a result, with the comparisons that pin each.
    reads: BTreeMap<String, usize>,
}

impl Pins<'_> {
    fn names_forwarder(&self, expression: &Expr) -> bool {
        dotted(expression).is_some_and(|spelled| self.names.contains(&spelled))
    }

    fn is_call(&self, expression: &Expr) -> bool {
        matches!(expression, Expr::Call(call) if self.names_forwarder(&call.func))
    }

    fn mentions(&self, statements: &[Stmt]) -> bool {
        let mut mentions = false;
        visit_exprs_in_statements(statements, &mut |part| {
            mentions |= self.names_forwarder(part)
                || matches!(part, Expr::Name(name) if self.reads.contains_key(name.id.as_str()));
        });
        mentions
    }

    /// Reads the statements of one block. False when one of them may leave
    /// the test, or may keep a later one or its own block from running.
    fn block(&mut self, statements: &[Stmt]) -> bool {
        // A result is pinned in the block that stores it: after a loop, a
        // local holds the last pass only.
        let mut held = BTreeSet::new();
        statements.iter().all(|statement| {
            if leaves(statement) {
                return false;
            }
            match statement {
                Stmt::Pass(_) | Stmt::Import(_) | Stmt::ImportFrom(_) => true,
                Stmt::Assert(assertion) => {
                    self.comparison(&assertion.test, &held);
                    true
                }
                Stmt::Expr(expression) => {
                    self.assert_equal(&expression.value, &held);
                    true
                }
                Stmt::Assign(assign) => {
                    if let [Expr::Name(target)] = assign.targets.as_slice()
                        && self.is_call(&assign.value)
                    {
                        self.calls += 1;
                        let local = target.id.to_string();
                        // Stored twice, or already a name with a value.
                        if self.known.contains(&local)
                            || self.reads.insert(local.clone(), 0).is_some()
                        {
                            return false;
                        }
                        held.insert(local);
                    }
                    true
                }
                Stmt::AnnAssign(_) | Stmt::AugAssign(_) => true,
                Stmt::With(with) => self.with(with),
                Stmt::For(each) => self.each(each),
                _ => false,
            }
        })
    }

    fn with(&mut self, with: &ast::StmtWith) -> bool {
        let context = match with.items.as_slice() {
            [item] => match &item.context_expr {
                Expr::Call(call) => Some(call),
                _ => None,
            },
            _ => None,
        };
        let named = context.and_then(|call| dotted(&call.func));
        match (context, named.as_deref()) {
            (Some(call), Some("pytest.raises" | "raises"))
                if matches!(
                    with.body.as_slice(),
                    [Stmt::Expr(only)] if self.is_call(&only.value)
                ) =>
            {
                self.calls += usize::from(
                    call.keywords
                        .iter()
                        .any(|keyword| keyword.arg.as_ref().is_some_and(|name| name == "match")),
                );
                true
            }
            (Some(_), Some("self.subTest")) => self.block(&with.body),
            // Another context manager may swallow what its block raises.
            _ => !self.mentions(&with.body) && !with.body.iter().any(leaves),
        }
    }

    /// `for size, want in [(1, "few"), (5, "few")]:`
    fn each(&mut self, each: &ast::StmtFor) -> bool {
        if !each.orelse.is_empty() {
            return false;
        }
        let items = match each.iter.as_ref() {
            Expr::List(list) => list.elts.as_slice(),
            Expr::Tuple(tuple) => tuple.elts.as_slice(),
            _ => &[],
        };
        if items.is_empty() || !items.iter().all(|item| is_literal(item, &self.known)) {
            return !self.mentions(&each.body) && !each.body.iter().any(leaves);
        }
        let mut targets = Vec::new();
        walk_expr(&each.target, &mut |part| {
            if let Expr::Name(name) = part {
                targets.push(name.id.to_string());
            }
        });
        for target in &targets {
            *self.targets.entry(target.clone()).or_default() += 1;
        }
        let known = self.known.clone();
        self.known.extend(targets);
        let read = self.block(&each.body);
        self.known = known;
        read
    }

    /// `self.assertEqual(<result>, <literal>)`, in either order.
    fn assert_equal(&mut self, expression: &Expr, held: &BTreeSet<String>) {
        if let Expr::Call(call) = expression
            && dotted(&call.func).as_deref() == Some("self.assertEqual")
            && let [left, right, ..] = call.args.as_slice()
        {
            self.sides(left, right, held);
        }
    }

    /// `<result> == <literal>`, in either order.
    fn comparison(&mut self, expression: &Expr, held: &BTreeSet<String>) {
        if let Expr::Compare(compare) = expression
            && matches!(compare.ops.as_slice(), [CmpOp::Eq])
            && let [right] = compare.comparators.as_slice()
        {
            self.sides(&compare.left, right, held);
        }
    }

    fn sides(&mut self, left: &Expr, right: &Expr, held: &BTreeSet<String>) {
        let result = if is_literal(right, &self.known) {
            left
        } else if is_literal(left, &self.known) {
            right
        } else {
            return;
        };
        if self.is_call(result) {
            self.calls += 1;
        } else if let Expr::Name(local) = result
            && held.contains(local.id.as_str())
            && let Some(reads) = self.reads.get_mut(local.id.as_str())
        {
            *reads += 1;
        }
    }
}

/// Whether the statements store into, delete from or reach an attribute of a
/// name `is_read` picks: `want[0] = ...`, `want.append(...)`.
fn changes_in_place(statements: &[Stmt], is_read: impl Fn(&str) -> bool) -> bool {
    let mut changes = false;
    visit_exprs_in_statements(statements, &mut |part| {
        let base = match part {
            Expr::Subscript(subscript) if !matches!(subscript.ctx, ast::ExprContext::Load) => {
                &subscript.value
            }
            Expr::Attribute(attribute) => &attribute.value,
            _ => return,
        };
        let mut base = base.as_ref();
        while let Expr::Subscript(inner) = base {
            base = &inner.value;
        }
        changes |= matches!(base, Expr::Name(name) if is_read(name.id.as_str()));
    });
    changes
}

/// How often the statements bind each name.
fn bindings(statements: &[Stmt]) -> BTreeMap<String, usize> {
    let mut bound: BTreeMap<String, usize> = BTreeMap::new();
    visit_exprs_in_statements(statements, &mut |part| {
        if let Expr::Name(name) = part
            && !matches!(name.ctx, ast::ExprContext::Load)
        {
            *bound.entry(name.id.to_string()).or_default() += 1;
        }
    });
    super::module_constants::visit_statements(statements, &mut |statement| {
        let mut bind = |name: &str| *bound.entry(name.to_string()).or_default() += 1;
        let mut import = |names: &[ast::Alias]| {
            for alias in names {
                let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                bind(name.split('.').next().unwrap_or(name));
            }
        };
        match statement {
            Stmt::Import(statement) => import(&statement.names),
            Stmt::ImportFrom(statement) => import(&statement.names),
            Stmt::FunctionDef(function) => bind(&function.name),
            Stmt::AsyncFunctionDef(function) => bind(&function.name),
            Stmt::ClassDef(class) => bind(&class.name),
            Stmt::Global(statement) => statement.names.iter().for_each(|name| bind(name)),
            Stmt::Nonlocal(statement) => statement.names.iter().for_each(|name| bind(name)),
            _ => {}
        }
    });
    bound
}

/// Whether the statement or one inside it may end the test early.
fn leaves(statement: &Stmt) -> bool {
    let mut leaves = false;
    super::module_constants::visit_statements(std::slice::from_ref(statement), &mut |part| {
        leaves |= matches!(
            part,
            Stmt::Return(_)
                | Stmt::Raise(_)
                | Stmt::Break(_)
                | Stmt::Continue(_)
                | Stmt::Try(_)
                | Stmt::TryStar(_)
        );
    });
    visit_exprs_in_statements(std::slice::from_ref(statement), &mut |part| {
        if let Expr::Call(call) = part
            && let Some(name) = dotted(&call.func)
        {
            leaves |= matches!(
                name.rsplit('.').next(),
                Some("skip" | "skipTest" | "xfail" | "exit" | "fail" | "importorskip")
            );
        }
        leaves |= matches!(part, Expr::Yield(_) | Expr::YieldFrom(_) | Expr::Await(_));
    });
    leaves
}

/// `run`, `app.run` or `pkg.app.run`.
fn dotted(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            Some(format!("{}.{}", dotted(&attribute.value)?, attribute.attr))
        }
        _ => None,
    }
}
