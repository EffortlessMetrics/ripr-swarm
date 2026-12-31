//! The everyday ways to check what a mock was called with (#23273).
//!
//! ```python
//! def f(client, n):
//!     client.send(n, timeout=5)      # was: timeout=10
//! ```
//!
//! `client.send.assert_called_once_with(1, timeout=5)` fails on the old line,
//! and so do `assert_called_with`, `assert_any_call`, `assert_has_calls` and an
//! equality on `call_args`, `call_args_list` or `mock_calls`. All but the first
//! can also be met by another call of the same method, so they count only when
//! there is no other: the function names the method once, outside a loop and a
//! nested function, and the test calls the function once with a mock that it
//! only configures and reads.
//!
//! A check of one part of the call (`call_args.kwargs["timeout"]`) counts only
//! when that part changed. An argument that has one value on both lines for the
//! input of the test (`n > 5` made `n > 3`, with `10`) did not change for it,
//! and no check of the call counts then, `assert_called_once_with` included. A
//! rewrite that changes the argument for no input (`n * 2` made `2 * n`) leaves
//! that check nothing to notice, and it keeps its credit.
//! Where that is not known, `assert_called_once_with` keeps the credit it has
//! without this module, and the other checks count unless the argument is a
//! condition.

use super::approx_band::parse_expression;
use super::argument_values::{Names, Unknown, is_condition, value_of};
use super::effect_alignment::{
    ChangedEffect, owner_call_arguments, owner_call_spreads, statement_call, visible_rewrite,
};
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::no_behavior::split_top_level_args;
use super::sink_alignment::parse_test_function_scope;
use super::{PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, ExprContext, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// The owner of a changed `receiver.method(..)` line on one of its parameters.
#[derive(Clone, Debug)]
pub(super) struct OwnerCall {
    /// The owner makes that call in one place, at most once per run, and lets
    /// nothing else make it.
    one: bool,
    /// Names the owner assigns.
    assigned: BTreeSet<String>,
    /// Locals its body binds once, outside any block, with what.
    locals: Vec<(String, Expr)>,
    /// Builtins that its module gives another meaning (`def len(x): ..`).
    replaced: Vec<String>,
}

impl OwnerCall {
    pub(super) fn of(source: &str, owner: &PythonOwner, line: &str) -> Option<Self> {
        let (callee, _) = statement_call(line.trim())?;
        let (receiver, method) = callee.split_once('.').unwrap_or((callee, ""));
        if !owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == receiver)
        {
            return None;
        }
        let lines: Vec<&str> = source
            .lines()
            .take(owner.end_line)
            .skip(owner.start_line.checked_sub(1)?)
            .collect();
        let (_, body) = parse_test_function_scope(&lines.join("\n"))?;
        let uses = Uses::of(&body, receiver, method);
        let stores = stores(&body);
        // What the function binds below the call says nothing of its arguments.
        let above = body
            .iter()
            .position(|statement| {
                Uses::of(std::slice::from_ref(statement), receiver, method).calls > 0
            })
            .and_then(|at| body.get(..at))
            .unwrap_or_default();
        Some(Self {
            one: !repeats(&body)
                && uses.calls == 1
                && uses.bare == 0
                && uses.bindings == 0
                && uses.stores == 0
                && !uses.escapes,
            locals: bound_once(above, &stores),
            replaced: replaced_builtins(source),
            assigned: stores.into_keys().collect(),
        })
    }

    /// The values the owner's names have in one call of the test.
    fn names(&self, owner: &PythonOwner, test: &PythonTest, call: usize) -> Names {
        let mut names = Names::new();
        let outer = names_of_test(test);
        let spreads = owner_call_spreads(test, owner)
            .get(call)
            .is_none_or(|spreads| *spreads);
        for parameter in &owner.parameters {
            let name = parameter.name.clone();
            let given = owner_call_arguments(test, owner, &name, false)
                .get(call)
                .and_then(|(_, argument)| *argument);
            if self.assigned.contains(&name) || spreads {
                names.bind(name, None, Unknown::Other);
            } else if let Some(given) = given {
                let given = parse_expression(given);
                let value = given.as_ref().and_then(|given| value_of(given, &outer));
                let unknown = match given {
                    Some(Expr::Name(given)) => Unknown::Given(given.id.to_string()),
                    _ => Unknown::Other,
                };
                names.bind(name, value, unknown);
            } else {
                let default = parameter.default.as_deref().and_then(parse_expression);
                let value = default.and_then(|default| value_of(&default, &Names::new()));
                names.bind(name, value, Unknown::Default);
            }
        }
        for name in &self.replaced {
            if !names.is_bound(name) {
                names.bind(name.clone(), None, Unknown::Other);
            }
        }
        for (name, value) in &self.locals {
            let value = value_of(value, &names);
            names.bind(name.clone(), value, Unknown::Other);
        }
        names
    }
}

/// The names a test binds once, and the literals its module binds once.
fn names_of_test(test: &PythonTest) -> Names {
    let mut names = Names::new();
    let Some((parameters, body)) = parse_test_function_scope(&test.body_text) else {
        return names;
    };
    let stores = stores(&body);
    let rebinding = &test.constant_rebinding;
    for constant in rebinding.module_constants.iter() {
        if !rebinding.rebinds(&constant.name)
            && !parameters.contains(&constant.name)
            && !stores.contains_key(&constant.name)
        {
            let value =
                parse_expression(&constant.value).and_then(|value| value_of(&value, &Names::new()));
            names.bind(constant.name.clone(), value, Unknown::Other);
        }
    }
    for (name, value) in bound_once(&body, &stores) {
        // `x = 1` below the call says nothing of the `x` the test is given.
        let value = value_of(&value, &names).filter(|_| !parameters.contains(&name));
        names.bind(name, value, Unknown::Other);
    }
    names
}

/// How often `body` assigns each plain name.
fn stores(body: &[Stmt]) -> BTreeMap<String, usize> {
    let mut stores = BTreeMap::new();
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && !matches!(name.ctx, ExprContext::Load)
        {
            *stores.entry(name.id.to_string()).or_default() += 1;
        }
    });
    stores
}

/// `name = value` statements of the body itself, for names it binds once.
fn bound_once(body: &[Stmt], stores: &BTreeMap<String, usize>) -> Vec<(String, Expr)> {
    body.iter()
        .filter_map(|statement| match statement {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Name(name)] if stores.get(name.id.as_str()) == Some(&1) => {
                    Some((name.id.to_string(), assign.value.as_ref().clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Whether some call of the owner that hands on `local` gives the changed
/// call other arguments than the old line did, or may do so.
pub(super) fn call_differs(
    owner_call: &OwnerCall,
    test: &PythonTest,
    owner: &PythonOwner,
    receiver: &str,
    local: Option<&str>,
    (line, old_line): (&str, Option<&str>),
) -> bool {
    owner_call_arguments(test, owner, receiver, false)
        .iter()
        .enumerate()
        .filter(|(_, (_, argument))| local.is_none() || *argument == local)
        .any(|(call, _)| {
            Changed::of(
                line,
                old_line,
                &owner_call.names(owner, test, call),
                may_differ,
            )
            .is_none_or(|changed| changed.seen_by(&Part::Call))
        })
}

/// What the changed line does to the arguments of the call.
#[derive(Clone, Debug)]
enum Changed {
    /// The old line made no such call.
    Whole,
    Parts {
        positional: Vec<usize>,
        keywords: Vec<String>,
        /// The number of positional arguments changed.
        count: bool,
    },
}

impl Changed {
    fn of(
        line: &str,
        old_line: Option<&str>,
        names: &Names,
        changed: fn(&str, &str, &Names) -> bool,
    ) -> Option<Self> {
        let (callee, arguments) = statement_call(line.trim())?;
        let Some(old_line) = old_line else {
            return Some(Self::Whole);
        };
        let (old_callee, old_arguments) = statement_call(old_line.trim())?;
        if old_callee != callee {
            return Some(Self::Whole);
        }
        let (new, old) = (arguments_of(arguments)?, arguments_of(old_arguments)?);
        let differ = |old: Option<&String>, new: Option<&String>| match (old, new) {
            (Some(old), Some(new)) => old != new && changed(old, new, names),
            (None, None) => false,
            _ => true,
        };
        let positional = (0..new.0.len().max(old.0.len()))
            .filter(|index| differ(old.0.get(*index), new.0.get(*index)))
            .collect();
        let keywords = new
            .1
            .keys()
            .chain(old.1.keys())
            .filter(|name| differ(old.1.get(*name), new.1.get(*name)))
            .cloned()
            .collect();
        Some(Self::Parts {
            positional,
            keywords,
            count: new.0.len() != old.0.len(),
        })
    }

    fn seen_by(&self, part: &Part) -> bool {
        let Self::Parts {
            positional,
            keywords,
            count,
        } = self
        else {
            return true;
        };
        match part {
            Part::Call => *count || !positional.is_empty() || !keywords.is_empty(),
            Part::Positionals => *count || !positional.is_empty(),
            Part::Keywords => !keywords.is_empty(),
            Part::Positional(index) => positional.contains(index),
            Part::Keyword(name) => keywords.contains(name),
        }
    }
}

type Arguments = (Vec<String>, BTreeMap<String, String>);

fn arguments_of(text: &str) -> Option<Arguments> {
    let mut found = Arguments::default();
    for argument in split_top_level_args(text) {
        let argument = argument.trim();
        if argument.starts_with('*') {
            return None;
        }
        // The end of `send(1, timeout=5,)`.
        if argument.is_empty() {
            continue;
        }
        match argument.split_once('=').filter(|(name, value)| {
            super::static_limits::is_simple_python_identifier(name.trim())
                && !value.starts_with('=')
        }) {
            Some((name, value)) => {
                found
                    .1
                    .insert(name.trim().to_string(), value.trim().to_string());
            }
            None => found.0.push(argument.to_string()),
        }
    }
    Some(found)
}

/// Whether two expressions are not known to give one value for this input and
/// another for some other.
fn may_differ(old: &str, new: &str, names: &Names) -> bool {
    match (parse_expression(old), parse_expression(new)) {
        (Some(old), Some(new)) => {
            names.differ(&old, &new) != Some(false)
                || value_of(&new, names).is_some() && !names.differ_for_another_input(&old, &new)
        }
        _ => true,
    }
}

/// Whether two expressions give two values for this input. A condition whose
/// value is not known may well give one, and so may a default that is not
/// read: neither counts.
fn values_differ(old: &str, new: &str, names: &Names) -> bool {
    let (Some(old_expr), Some(new_expr)) = (parse_expression(old), parse_expression(new)) else {
        return false;
    };
    names.differ(&old_expr, &new_expr).unwrap_or_else(|| {
        ![&old_expr, &new_expr]
            .iter()
            .any(|side| is_condition(side) || names.is_unread_default(side))
            && visible_rewrite(old, new)
    })
}

/// What one test reads of the changed call.
#[derive(Debug)]
pub(super) struct MockCallChecks {
    changed: Changed,
    /// The mock and the method the owner calls on it (empty for `mock(..)`).
    local: String,
    method: String,
    /// The test makes the mock itself, so no call came before the owner's.
    built_here: bool,
    /// Names the test binds once to the call or a part of it.
    parts: BTreeMap<String, Part>,
    /// Names the test takes from the recorded call or from what the owner
    /// returned: they hold whatever the line does.
    taken: BTreeSet<String>,
}

/// A part of the recorded call.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Call,
    Positionals,
    Keywords,
    Positional(usize),
    Keyword(String),
}

impl MockCallChecks {
    /// `local` is the name the test passes for the receiver, in its only call
    /// of the owner.
    pub(super) fn of(
        effect: &ChangedEffect,
        owner_call: &OwnerCall,
        test: &PythonTest,
        owner: &PythonOwner,
        local: &str,
        (line, old_line): (&str, Option<&str>),
    ) -> Option<Self> {
        if !owner_call.one {
            return None;
        }
        let ChangedEffect::CallOnParameter { method, .. } = effect else {
            return None;
        };
        let changed = Changed::of(
            line,
            old_line,
            &owner_call.names(owner, test, 0),
            values_differ,
        )?;
        let (parameters, body) = parse_test_function_scope(&test.body_text)?;
        if repeats(&body) || branches(&body) || copies_a_signature(&body, local) {
            return None;
        }
        // `x[0].append(2)`: what the owner is given is not what `x` was bound to.
        let grows = owner.parameters.iter().any(|parameter| {
            let calls = owner_call_arguments(test, owner, &parameter.name, false);
            calls.iter().any(|(_, argument)| {
                matches!(argument.and_then(parse_expression), Some(Expr::Name(given))
                    if changes(&body, given.id.as_str(), false))
            })
        });
        if grows {
            return None;
        }
        let uses = Uses::of(&body, local, method);
        let built_here = uses.bindings == 1 && !parameters.iter().any(|name| name == local);
        // One bare use hands the mock to the owner.
        if uses.calls > 0 || uses.bare != 1 || uses.escapes || !(built_here || uses.bindings == 0) {
            return None;
        }
        let mut found = Self {
            changed,
            local: local.to_string(),
            method: method.clone(),
            built_here,
            parts: BTreeMap::new(),
            taken: names_taken(&body, local),
        };
        found.read_bindings(&body);
        Some(found)
    }

    /// `args, kwargs = mock.m.call_args`, `kwargs = mock.m.call_args.kwargs`.
    fn read_bindings(&mut self, body: &[Stmt]) {
        let stores = stores(body);
        let mut bound = Vec::new();
        visit_statements(body, &mut |statement| {
            let Stmt::Assign(assign) = statement else {
                return;
            };
            let ([target], Some(part)) = (assign.targets.as_slice(), self.part(&assign.value))
            else {
                return;
            };
            match target {
                Expr::Name(name) => bound.push((name.id.to_string(), part)),
                Expr::Tuple(tuple) if part == Part::Call => {
                    if let [Expr::Name(args), Expr::Name(kwargs)] = tuple.elts.as_slice() {
                        bound.push((args.id.to_string(), Part::Positionals));
                        bound.push((kwargs.id.to_string(), Part::Keywords));
                    }
                }
                _ => {}
            }
        });
        bound.retain(|(name, _)| stores.get(name) == Some(&1) && !changes(body, name, false));
        self.parts = bound.into_iter().collect();
    }

    /// Whether `assertion`, which runs after the owner call, passes on the new
    /// line only.
    pub(super) fn observes(&self, assertion: &str) -> bool {
        let Some((_, statements)) = parse_test_function_scope(assertion) else {
            return false;
        };
        let [statement] = statements.as_slice() else {
            return false;
        };
        match statement {
            Stmt::Assert(assert) => self.condition_observes(&assert.test),
            Stmt::Expr(expr) => match expr.value.as_ref() {
                Expr::Call(call) => self.call_observes(call),
                _ => false,
            },
            _ => false,
        }
    }

    fn condition_observes(&self, condition: &Expr) -> bool {
        match condition {
            Expr::BoolOp(both) if matches!(both.op, ast::BoolOp::And) => both
                .values
                .iter()
                .any(|value| self.condition_observes(value)),
            Expr::Compare(compare) => {
                match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                    ([CmpOp::Eq], [right]) => self.equality_observes(&compare.left, right),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn call_observes(&self, call: &ast::ExprCall) -> bool {
        let Expr::Attribute(check) = call.func.as_ref() else {
            return false;
        };
        let expected = call.args.iter();
        let given = call.keywords.iter().map(|keyword| &keyword.value);
        // `self.assertEqual(..)` reads the call on one side by design.
        if !check.attr.as_str().ends_with("Equal")
            && expected.chain(given).any(|value| self.is_taken(value))
        {
            return false;
        }
        let last_call = self.changed.seen_by(&Part::Call);
        match check.attr.as_str() {
            "assertEqual" | "assertDictEqual" | "assertTupleEqual" | "assertListEqual" => {
                matches!(check.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
                    && matches!(call.args.as_slice(), [left, right, ..]
                        if self.equality_observes(left, right))
            }
            "assert_called_with" => {
                last_call && self.is_method(&check.value) && pins_arguments(call)
            }
            // Any earlier call may meet these two.
            "assert_any_call" => {
                last_call && self.built_here && self.is_method(&check.value) && pins_arguments(call)
            }
            "assert_has_calls" => {
                last_call
                    && self.built_here
                    && call.args.first().is_some_and(|calls| {
                        self.is_method(&check.value) && lists_one_call(calls, "")
                            || self.is_mock(&check.value)
                                && !self.method.is_empty()
                                && lists_one_call(calls, &self.method)
                    })
            }
            _ => false,
        }
    }

    fn equality_observes(&self, left: &Expr, right: &Expr) -> bool {
        self.compared_to(left, right) || self.compared_to(right, left)
    }

    /// Whether `expr` reads what the test took from the run itself.
    fn is_taken(&self, expr: &Expr) -> bool {
        let mut taken = false;
        walk_expr(expr, &mut |inner| {
            taken |= matches!(inner, Expr::Name(name) if self.taken.contains(name.id.as_str()));
        });
        taken
    }

    fn compared_to(&self, read: &Expr, expected: &Expr) -> bool {
        if self.is_taken(expected) {
            return false;
        }
        if let Expr::Attribute(list) = read
            && self.changed.seen_by(&Part::Call)
        {
            let method_list = matches!(list.attr.as_str(), "call_args_list" | "mock_calls")
                && self.is_method(&list.value);
            let mock_list = matches!(list.attr.as_str(), "mock_calls" | "method_calls")
                && !self.method.is_empty()
                && self.is_mock(&list.value);
            if method_list && lists_one_call(expected, "")
                || mock_list && lists_one_call(expected, &self.method)
            {
                return true;
            }
        }
        let Some(part) = self.part(read) else {
            return false;
        };
        self.changed.seen_by(&part)
            && match part {
                Part::Call => is_call_of(expected, ""),
                Part::Positionals => {
                    matches!(expected, Expr::Tuple(tuple) if tuple.elts.iter().all(is_pinned))
                }
                Part::Keywords => match expected {
                    Expr::Dict(dict) => {
                        dict.keys.iter().all(Option::is_some) && dict.values.iter().all(is_pinned)
                    }
                    Expr::Call(call) => {
                        matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "dict")
                            && call.args.is_empty()
                            && pins_arguments(call)
                    }
                    _ => false,
                },
                Part::Positional(_) | Part::Keyword(_) => is_pinned(expected),
            }
    }

    /// The part of the recorded call that `expr` reads.
    fn part(&self, expr: &Expr) -> Option<Part> {
        match expr {
            Expr::Name(name) => self.parts.get(name.id.as_str()).cloned(),
            Expr::Attribute(read) => match read.attr.as_str() {
                "call_args" => self.is_method(&read.value).then_some(Part::Call),
                "args" => (self.part(&read.value)? == Part::Call).then_some(Part::Positionals),
                "kwargs" => (self.part(&read.value)? == Part::Call).then_some(Part::Keywords),
                _ => None,
            },
            Expr::Subscript(read) => {
                let Expr::Constant(key) = read.slice.as_ref() else {
                    return None;
                };
                if let Expr::Attribute(list) = read.value.as_ref()
                    && list.attr.as_str() == "call_args_list"
                {
                    return (self.is_method(&list.value) && index(&key.value) == Some(0))
                        .then_some(Part::Call);
                }
                match (self.part(&read.value)?, &key.value) {
                    (Part::Call, key) => match index(key)? {
                        0 => Some(Part::Positionals),
                        1 => Some(Part::Keywords),
                        _ => None,
                    },
                    (Part::Positionals, key) => index(key).map(Part::Positional),
                    (Part::Keywords, Constant::Str(name)) => Some(Part::Keyword(name.clone())),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn is_mock(&self, expr: &Expr) -> bool {
        is_name(expr, &self.local)
    }

    fn is_method(&self, expr: &Expr) -> bool {
        is_method(expr, &self.local, &self.method)
    }
}

fn index(key: &Constant) -> Option<usize> {
    match key {
        Constant::Int(value) => value.to_string().parse().ok(),
        _ => None,
    }
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(found) if found.id.as_str() == name)
}

fn is_method(expr: &Expr, local: &str, method: &str) -> bool {
    if method.is_empty() {
        return is_name(expr, local);
    }
    matches!(expr, Expr::Attribute(read)
        if read.attr.as_str() == method && is_name(&read.value, local))
}

/// `[call(1)]`, or `[call.send(1)]` for the method `send`.
fn lists_one_call(expr: &Expr, method: &str) -> bool {
    matches!(expr, Expr::List(list)
        if matches!(list.elts.as_slice(), [only] if is_call_of(only, method)))
}

/// `call(1)` / `mock.call(1)`, or `call.send(1)` for the method `send`.
fn is_call_of(expr: &Expr, method: &str) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let is_call = |expr: &Expr| {
        matches!(
            expr_full_name(expr).as_deref(),
            Some("call" | "mock.call" | "mocker.call" | "unittest.mock.call")
        )
    };
    pins_arguments(call)
        && match call.func.as_ref() {
            Expr::Attribute(read) if !method.is_empty() => {
                read.attr.as_str() == method && is_call(&read.value)
            }
            callee => method.is_empty() && is_call(callee),
        }
}

/// Every argument is given, and none accepts whatever it is compared with.
fn pins_arguments(call: &ast::ExprCall) -> bool {
    !(call.args.is_empty() && call.keywords.is_empty())
        && call.args.iter().all(is_pinned)
        && call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && is_pinned(&keyword.value))
}

fn is_pinned(expr: &Expr) -> bool {
    let mut pinned = true;
    walk_expr(expr, &mut |inner| {
        pinned &= match inner {
            Expr::Starred(_) => false,
            // `Anything()`: an object may define its own equality.
            Expr::Call(call) => {
                !call.args.is_empty()
                    || !call.keywords.is_empty()
                    || expr_full_name(&call.func).is_some_and(|name| {
                        name.rsplit('.')
                            .next()
                            .is_some_and(|last| !last.starts_with(char::is_uppercase))
                    })
            }
            Expr::Name(name) => name.id.as_str() != "ANY",
            Expr::Attribute(read) => read.attr.as_str() != "ANY" && !is_record(read.attr.as_str()),
            _ => true,
        };
    });
    pinned
}

/// Whether an assertion or a call may be left out in some run: one below an
/// `if`, or in a `try`.
pub(super) fn branches(body: &[Stmt]) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::If(_) | Stmt::Try(_) | Stmt::TryStar(_) => true,
        Stmt::With(with) => branches(&with.body),
        Stmt::AsyncWith(with) => branches(&with.body),
        _ => false,
    })
}

/// A mock with the signature of a real object takes `5` and `timeout=5` for
/// the same call.
fn copies_a_signature(body: &[Stmt], local: &str) -> bool {
    let copies = |made: &Expr| match made {
        Expr::Call(call) => {
            expr_full_name(&call.func).is_some_and(|name| name.ends_with("create_autospec"))
                || call.keywords.iter().any(|keyword| {
                    keyword.arg.as_ref().is_none_or(|name| {
                        matches!(name.as_str(), "spec" | "spec_set" | "autospec")
                    })
                })
        }
        _ => false,
    };
    let mut found = false;
    visit_bindings(body, &mut |target, value| {
        found |= names_stored(target).iter().any(|name| name == local) && copies(value);
    });
    found
}

/// Each target `body` binds in a statement, with the value it comes from.
fn visit_bindings(body: &[Stmt], visit: &mut impl FnMut(&Expr, &Expr)) {
    visit_statements(body, &mut |statement| match statement {
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                visit(target, &assign.value);
            }
        }
        Stmt::AnnAssign(assign) => {
            if let Some(value) = &assign.value {
                visit(&assign.target, value);
            }
        }
        Stmt::AugAssign(assign) => visit(&assign.target, &assign.value),
        Stmt::With(ast::StmtWith { items, .. })
        | Stmt::AsyncWith(ast::StmtAsyncWith { items, .. }) => {
            for item in items {
                if let Some(target) = &item.optional_vars {
                    visit(target, &item.context_expr);
                }
            }
        }
        _ => {}
    });
}

/// The plain names in a target.
fn names_stored(target: &Expr) -> Vec<String> {
    let mut names = Vec::new();
    walk_expr(target, &mut |inner| {
        if let Expr::Name(name) = inner
            && !matches!(name.ctx, ExprContext::Load)
        {
            names.push(name.id.to_string());
        }
    });
    names
}

/// The names `body` takes, directly or through another name, from the calls a
/// mock recorded or from a call that is handed the mock `local`.
fn names_taken(body: &[Stmt], local: &str) -> BTreeSet<String> {
    let mut taken = BTreeSet::new();
    visit_bindings(body, &mut |target, value| {
        let mut reads = false;
        walk_expr(value, &mut |inner| {
            reads |= match inner {
                Expr::Name(name) => taken.contains(name.id.as_str()),
                Expr::Attribute(read) => is_record(read.attr.as_str()),
                Expr::Call(call) => call
                    .args
                    .iter()
                    .chain(call.keywords.iter().map(|keyword| &keyword.value))
                    .any(|argument| is_name(argument, local)),
                _ => false,
            };
        });
        if reads {
            taken.extend(names_stored(target));
        }
    });
    taken
}

/// Whether the mock keeps its calls in the attribute `name`.
fn is_record(name: &str) -> bool {
    matches!(
        name,
        "call_args" | "call_args_list" | "mock_calls" | "method_calls"
    )
}

/// Whether `body` may change the object that `name` holds: `name["n"] = 1`,
/// `name.update(..)`, `del name["n"]`. With `recorded`, only the calls that the
/// mock `name` keeps: `name.send.call_args.kwargs["n"] = 1`.
fn changes(body: &[Stmt], name: &str, recorded: bool) -> bool {
    let of_name = |object: &Expr| {
        let mut record = false;
        walk_expr(object, &mut |inner| {
            record |= matches!(inner, Expr::Attribute(read) if is_record(read.attr.as_str()));
        });
        starts_at(object, name) && (record || !recorded)
    };
    let mut found = false;
    visit_exprs_in_statements(body, &mut |expr| {
        found |= match expr {
            Expr::Subscript(write) => {
                !matches!(write.ctx, ExprContext::Load) && of_name(&write.value)
            }
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Attribute(method)
                    if changes_its_object(method.attr.as_str()) && of_name(&method.value))
            }
            _ => false,
        };
    });
    found
}

fn changes_its_object(method: &str) -> bool {
    matches!(
        method,
        "update" | "pop" | "popitem" | "clear" | "setdefault" | "append" | "extend" | "remove"
    )
}

/// The builtins [`value_of`] works out that `source` binds at its top level.
fn replaced_builtins(source: &str) -> Vec<String> {
    let binds = |line: &str, name: &str| {
        let words = || line.split(|c: char| !(c.is_alphanumeric() || c == '_'));
        let mut first = words();
        match first.next() {
            Some("async") => first.nth(1) == Some(name),
            Some("def" | "class") => first.next() == Some(name),
            Some("from" | "import") => words().any(|word| word == name),
            // `len = ..`, `len: Any = ..`, `len, rest = ..`
            Some(word) => {
                word == name && line[name.len()..].trim_start().starts_with(['=', ':', ','])
            }
            None => false,
        }
    };
    [
        "abs", "bool", "int", "len", "list", "max", "min", "round", "str", "tuple",
    ]
    .iter()
    .filter(|name| source.lines().any(|line| binds(line, name)))
    .map(ToString::to_string)
    .collect()
}

/// A loop, comprehension, lambda or nested definition: a call written once
/// may run more often, or somewhere else.
fn repeats(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |statement| {
        found |= matches!(
            statement,
            Stmt::For(_)
                | Stmt::AsyncFor(_)
                | Stmt::While(_)
                | Stmt::FunctionDef(_)
                | Stmt::AsyncFunctionDef(_)
                | Stmt::ClassDef(_)
                | Stmt::Match(_)
        );
    });
    visit_exprs_in_statements(body, &mut |expr| {
        found |= matches!(
            expr,
            Expr::ListComp(_)
                | Expr::SetComp(_)
                | Expr::DictComp(_)
                | Expr::GeneratorExp(_)
                | Expr::Lambda(_)
        );
    });
    found
}

/// How a function uses the object `name` and its method.
#[derive(Default)]
struct Uses {
    /// Calls of the method.
    calls: usize,
    /// Assignments to `name` itself.
    bindings: usize,
    /// `name` not followed by an attribute: handed on, stored or returned.
    bare: usize,
    /// Assignments to an attribute of `name`.
    stores: usize,
    /// The method itself is handed on, or the recorded calls are changed.
    escapes: bool,
}

impl Uses {
    fn of(body: &[Stmt], name: &str, method: &str) -> Self {
        let mut uses = Self::default();
        let (mut names, mut read, mut methods, mut method_read) = (0, 0, 0, 0);
        visit_statements(body, &mut |statement| {
            // `if client:` and `client is None` hand nothing on.
            let test = match statement {
                Stmt::If(branch) => &branch.test,
                Stmt::Assert(assert) => &assert.test,
                _ => return,
            };
            read += usize::from(is_name(test, name));
        });
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(found) if found.id.as_str() == name => {
                if matches!(found.ctx, ExprContext::Load) {
                    names += 1;
                } else {
                    uses.bindings += 1;
                }
            }
            Expr::Call(call) => {
                uses.calls += usize::from(is_method(&call.func, name, method));
                if method.is_empty() && is_name(&call.func, name) {
                    read += 1;
                }
            }
            Expr::Compare(compare)
                if compare
                    .ops
                    .iter()
                    .all(|op| matches!(op, CmpOp::Is | CmpOp::IsNot)) =>
            {
                read += std::iter::once(compare.left.as_ref())
                    .chain(&compare.comparators)
                    .filter(|operand| is_name(operand, name))
                    .count();
            }
            Expr::Attribute(attribute) => {
                read += usize::from(is_name(&attribute.value, name));
                if !method.is_empty() {
                    methods += usize::from(is_method(expr, name, method));
                    method_read += usize::from(is_method(&attribute.value, name, method));
                }
                if starts_at(&attribute.value, name) {
                    let attr = attribute.attr.as_str();
                    let store = !matches!(attribute.ctx, ExprContext::Load);
                    uses.stores += usize::from(store);
                    uses.escapes |= store && !matches!(attr, "return_value" | "side_effect")
                        || matches!(
                            attr,
                            "reset_mock" | "attach_mock" | "configure_mock" | "mock_add_spec"
                        );
                }
            }
            _ => {}
        });
        uses.escapes |= changes(body, name, true);
        uses.bare = names - names.min(read);
        uses.escapes |= methods > method_read + uses.calls;
        uses
    }
}

fn starts_at(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Attribute(read) => starts_at(&read.value, name),
        Expr::Subscript(read) => starts_at(&read.value, name),
        expr => is_name(expr, name),
    }
}
