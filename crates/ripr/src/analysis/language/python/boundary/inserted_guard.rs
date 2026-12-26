//! An `if` / `elif` a change inserts with its whole body, whose comparison is
//! strict (`if v < 0:`), #21929.
//!
//! The boundary value of a strict comparison does not enter the new arm: with
//! `if v < 0: return 0` inserted, `f(0)` runs the code it ran before, so a
//! test at `v == 0` passes on both versions. The input that tells the versions
//! apart is one the new condition accepts, `v == -1`. This names such an input
//! and credits only a call that has one.
//!
//! The reading engages when the arm is all new: the header and its body are
//! added with no old counterpart, nothing was removed in their place, and no
//! line of a following `elif` / `else` was added (`inserted_guard_lines`). A
//! guard wrapped around old code is not such an arm. The input at its
//! boundary skips code that used to run.
//!
//! An inclusive comparison (`<=`, `>=`) keeps the equality rule: its boundary
//! value enters the arm.
//!
//! A call is a witness when all of this is read:
//! - the whole condition holds for its arguments;
//! - every condition decided before the header lets the call get there;
//! - the body can show in what the test reads: it returns, raises, changes
//!   something the function goes on to read, or stores an attribute the test
//!   names. A body that only logs leaves the result alone;
//! - the new code does not return the value the old code returned, where both
//!   can be computed (`if n < 1: return 0` above `return n * 2` for `n == 0`).

use super::guarded_rebinding::owner_function;
use super::length_boundary::{condition_on_line, expects_an_exception};
use super::{
    BoundaryActivation, CallRow, ObservedCalls, PythonBoundaryEvidence, PythonModuleConstant,
    PythonOwner, PythonRelatedCandidate, ValueContext, ValueFact, is_python_identifier_char,
    list_or_unresolved, resolve_gate_operand, static_operand,
};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python::connective_swap::{compare, plain_string};
use crate::analysis::language::python::constant_arithmetic;
use crate::analysis::language::python::guard_atoms::guard_condition_holds;
use crate::analysis::language::python::module_constants::{
    body_bound_names, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::module_value::Value;
use crate::analysis::language::python::source_utils::SourceText;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// How far past the bound a separating input is looked for.
const SEARCH: i128 = 8;

/// The added lines of `changed` that are the one-line header of an `if` or
/// `elif` arm the diff inserts whole.
pub(in crate::analysis::language::python) fn inserted_guard_lines(
    source: Option<&str>,
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let header = |text: &str| {
        let text = text.trim_start();
        (text.starts_with("if ") || text.starts_with("elif ")) && text.contains(['<', '>'])
    };
    let Some(source) = source.filter(|_| {
        changed
            .added_lines
            .iter()
            .any(|line| header(&line.text) && !counterparts.contains_key(&line.line))
    }) else {
        return found;
    };
    let Ok(module) = parse_module_shared(&changed.path, source) else {
        return found;
    };
    let Mod::Module(module) = module.as_ref() else {
        return found;
    };
    let text = SourceText::new(source);
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|line| line.line).collect();
    let added_line = |line: usize| added.contains(&line);
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let code = |line: usize| {
        lines
            .get(line - 1)
            .copied()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
    };
    let new = |line: usize| added_line(line) && !counterparts.contains_key(&line);
    let paired: BTreeSet<usize> = counterparts.values().map(|line| line.line).collect();
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::If(arm) = stmt else {
            return;
        };
        let Some(closing) = arm.body.last() else {
            return;
        };
        let start = text.line_for_offset(usize::from(arm.test.range().start()));
        let test_end = text.line_for_offset(usize::from(arm.test.range().end()));
        let end = text.line_for_offset(usize::from(closing.range().end()));
        let chain_end = text.line_for_offset(usize::from(arm.range().end()));
        if start != test_end
            || !new(start)
            || !(start + 1..=end).all(|line| new(line) || code(line).is_none())
            || (end + 1..=chain_end).any(added_line)
        {
            return;
        }
        // Old code that stood where the arm stands, or that moved into it,
        // ran for the inputs the condition now turns away.
        let mut run_start = start;
        while run_start > 1 && added_line(run_start - 1) {
            run_start -= 1;
        }
        let replaced = changed.removed_lines.iter().any(|removed| {
            let text = removed.text.trim();
            let stood_here = (run_start..=end + 1).contains(&removed.new_side_line)
                && !paired.contains(&removed.line)
                && !text.is_empty()
                && !text.starts_with('#');
            let moved = (start + 1..=end).any(|line| code(line) == Some(text));
            stood_here || moved
        });
        if !replaced {
            found.insert(start);
        }
    });
    found
}

/// The test calls, as the boundary rule read them.
pub(super) struct Calls<'a> {
    pub(super) rows: &'a [&'a CallRow],
    /// Some strong related call bound no row.
    pub(super) gaps: bool,
    /// The owner call a fixture or `setUp` makes, if any.
    pub(super) setup_side: Option<&'a str>,
    pub(super) constants: &'a [PythonModuleConstant],
    pub(super) related: &'a [PythonRelatedCandidate<'a>],
}

/// The one strict comparison of the inserted condition.
struct Strict<'a> {
    left: &'a str,
    operator: &'static str,
    right: &'a str,
}

/// A value the compared operand can take to satisfy the comparison.
struct Entering<'a> {
    variable: &'a str,
    bound: i128,
    up: bool,
}

impl Entering<'_> {
    fn values(&self) -> impl Iterator<Item = i128> + '_ {
        (0..SEARCH).map(|step| {
            if self.up {
                self.bound + step
            } else {
                self.bound - step
            }
        })
    }
}

impl<'a> Strict<'a> {
    /// The integers past a numeric bound, nearest first.
    fn entering(&self, constants: &[PythonModuleConstant]) -> Option<Entering<'a>> {
        let number = |operand: &str| {
            static_operand(operand, constants)?
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && value.abs() < 1e15)
        };
        let (variable, bound, variable_left) = match (number(self.left), number(self.right)) {
            (None, Some(bound)) => (self.left, bound, true),
            (Some(bound), None) => (self.right, bound, false),
            _ => return None,
        };
        let up = (self.operator == ">") == variable_left;
        let bound = if up {
            bound.floor() as i128 + 1
        } else {
            bound.ceil() as i128 - 1
        };
        Some(Entering {
            variable,
            bound,
            up,
        })
    }
}

/// The inserted arm, read from the owner's own source.
struct Arm<'a> {
    source: &'a str,
    function: &'a ast::StmtFunctionDef,
    found: &'a ast::StmtIf,
    /// The statement a call that skips the arm runs next, in the same block.
    next: Option<&'a Stmt>,
    /// The conditions decided before the header, and the result each must
    /// have. None when an earlier statement may leave in a way not read.
    path: Option<Vec<(&'a Expr, bool)>>,
}

fn find_arm<'a>(
    body: &'a [Stmt],
    line: usize,
    text: &SourceText<'_>,
) -> Option<(&'a ast::StmtIf, Option<&'a Stmt>)> {
    for (index, stmt) in body.iter().enumerate() {
        if let Stmt::If(found) = stmt {
            if text.line_for_offset(usize::from(found.test.range().start())) == line {
                let next = body.get(index + 1).filter(|_| found.orelse.is_empty());
                return Some((found, next));
            }
            if let Some(arm) = find_arm(&found.body, line, text) {
                return Some(arm);
            }
            // What follows an `elif` arm stands after the whole chain.
            if let Some((arm, next)) = find_arm(&found.orelse, line, text) {
                return Some((arm, next));
            }
        }
    }
    None
}

impl<'a> Arm<'a> {
    fn of(module: &'a [Stmt], source: &'a str, owner: &PythonOwner, line: usize) -> Option<Self> {
        let function = owner_function(module, source, owner)?;
        let text = SourceText::new(source);
        let (found, next) = find_arm(&function.body, line, &text)?;
        let mut path = Vec::new();
        let reached = condition_on_line(&function.body, line, &text, &mut path).is_some();
        Some(Self {
            source,
            function,
            found,
            next,
            path: reached.then_some(path),
        })
    }

    fn text(&self, expr: &Expr) -> &'a str {
        self.source
            .get(usize::from(expr.range().start())..usize::from(expr.range().end()))
            .unwrap_or_default()
    }

    /// The one strict comparison of the condition. None when it holds none,
    /// or more than one.
    fn strict(&self) -> Option<Strict<'a>> {
        let mut found = Vec::new();
        plain_comparisons(&self.found.test, &mut found);
        let [compare] = found.as_slice() else {
            return None;
        };
        Some(Strict {
            left: self.text(&compare.left),
            operator: if matches!(compare.ops.as_slice(), [ast::CmpOp::Lt]) {
                "<"
            } else {
                ">"
            },
            right: self.text(compare.comparators.first()?),
        })
    }

    /// Whether the call gets to the header.
    fn reached(&self, owner: &PythonOwner, row: &CallRow, calls: &Calls<'_>) -> Option<bool> {
        let mut read = Some(true);
        for (test, needed) in self.path.as_ref()? {
            let at = self.source[..usize::from(test.range().start())]
                .matches('\n')
                .count();
            match guard_condition_holds(
                owner,
                self.text(test),
                at,
                row,
                calls.constants,
                self.source,
            ) {
                Some(holds) if holds == *needed => {}
                Some(_) => return Some(false),
                None => read = None,
            }
        }
        read
    }

    /// Whether a statement before the header may raise on its own.
    fn may_raise_first(&self) -> bool {
        fn steps(body: &[Stmt], start: usize) -> bool {
            body.iter()
                .take_while(|stmt| usize::from(stmt.range().start()) < start)
                .any(|stmt| match stmt {
                    Stmt::Expr(expr) => !matches!(expr.value.as_ref(), Expr::Constant(_)),
                    Stmt::Assign(assign) => {
                        !matches!(assign.value.as_ref(), Expr::Constant(_) | Expr::Name(_))
                    }
                    Stmt::If(found) => {
                        usize::from(found.range().end()) > start
                            && usize::from(found.test.range().start()) != start
                            && (steps(&found.body, start) || steps(&found.orelse, start))
                    }
                    Stmt::Pass(_) => false,
                    _ => true,
                })
        }
        steps(
            &self.function.body,
            usize::from(self.found.test.range().start()),
        )
    }

    /// What the caller can see of a run of the body: it leaves with a result
    /// or an exception, or changes something the function reads after it.
    fn shown(&self) -> Shown {
        let end = usize::from(self.found.range().end());
        let mut later = BTreeSet::new();
        visit_exprs_in_statements(&self.function.body, &mut |expr| match expr {
            Expr::Name(name)
                if matches!(name.ctx, ExprContext::Load)
                    && usize::from(name.range().start()) >= end =>
            {
                later.insert(name.id.to_string());
            }
            Expr::Attribute(read)
                if matches!(read.ctx, ExprContext::Load)
                    && usize::from(read.range().start()) >= end =>
            {
                later.insert(format!(".{}", read.attr));
            }
            _ => {}
        });
        let mut own = body_bound_names(&self.function.body).unwrap_or_default();
        own.extend(parameters(self.function).map(str::to_string));
        let mut shown = Shown::default();
        shown.read(&self.found.body, &later, &own);
        shown
    }

    /// The new and the old result where both are plain expressions the
    /// evaluator computes: the body is one `return`, or rebinds one name, and
    /// the statement a call that skips it runs next is a `return`.
    fn results(&self, owner: &PythonOwner, row: &CallRow) -> Option<(Value, Value)> {
        let Some(Stmt::Return(next)) = self.next else {
            return None;
        };
        let [body] = self.found.body.as_slice() else {
            return None;
        };
        let arm = usize::from(self.found.range().start())..usize::from(self.found.range().end());
        let mut stored = BTreeSet::new();
        visit_exprs_in_statements(&self.function.body, &mut |expr| {
            if let Expr::Name(name) = expr
                && !matches!(name.ctx, ExprContext::Load)
                && !arm.contains(&usize::from(name.range().start()))
            {
                stored.insert(name.id.to_string());
            }
        });
        // The arm itself may rebind the parameter: the call's value holds up
        // to it.
        let mut bindings: Vec<(String, Value)> = row
            .bindings
            .iter()
            .filter(|(name, _)| {
                owner.term_facts.is_stable_parameter(name)
                    || (matches!(body, Stmt::Assign(_)) && !stored.contains(name.as_str()))
            })
            .filter_map(|(name, binding)| {
                Some((name.clone(), constant_arithmetic::literal(&binding.value)?))
            })
            .collect();
        let next = next.value.as_deref()?;
        let old = constant_arithmetic::run(next, &bindings)?;
        let new = match body {
            Stmt::Return(new) => constant_arithmetic::run(new.value.as_deref()?, &bindings)?,
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return None;
                };
                let value = constant_arithmetic::run(&assign.value, &bindings)?;
                bindings.retain(|(name, _)| name != target.id.as_str());
                bindings.push((target.id.to_string(), value));
                constant_arithmetic::run(next, &bindings)?
            }
            _ => return None,
        };
        Some((new, old))
    }

    /// Whether the call gets different values from the new and the old code.
    /// None when they are not both computed.
    fn tells(&self, owner: &PythonOwner, row: &CallRow) -> Option<bool> {
        let (new, old) = self.results(owner, row)?;
        Some(!equal_values(&new, &old)?)
    }
}

fn parameters(function: &ast::StmtFunctionDef) -> impl Iterator<Item = &str> {
    function
        .args
        .posonlyargs
        .iter()
        .chain(&function.args.args)
        .chain(&function.args.kwonlyargs)
        .map(|parameter| parameter.def.arg.as_str())
}

/// What an inserted body changes that a test can read.
#[derive(Default)]
struct Shown {
    /// The result, or a value the owner reads after the arm.
    result: bool,
    /// Attributes stored on an object the caller holds (`self.total = 0`),
    /// which only a test that names one of them reads.
    attributes: Vec<String>,
}

impl Shown {
    fn read(&mut self, body: &[Stmt], later: &BTreeSet<String>, own: &[String]) {
        for stmt in body {
            match stmt {
                Stmt::Return(_) | Stmt::Raise(_) => self.result = true,
                Stmt::Assign(assign) => {
                    for target in &assign.targets {
                        self.store(target, later);
                    }
                }
                Stmt::AugAssign(assign) => self.store(&assign.target, later),
                Stmt::AnnAssign(assign) if assign.value.is_some() => {
                    self.store(&assign.target, later);
                }
                Stmt::With(with) => self.read(&with.body, later, own),
                // `items.append(v)` on a value the function goes on to use.
                Stmt::Expr(expr) => {
                    if let Expr::Call(call) = expr.value.as_ref()
                        && let Expr::Attribute(method) = call.func.as_ref()
                        && let Expr::Name(name) = method.value.as_ref()
                        && !matches!(name.id.as_str(), "self" | "cls")
                        && later.contains(name.id.as_str())
                        && own.iter().any(|local| local == name.id.as_str())
                    {
                        self.result = true;
                    }
                }
                _ => {}
            }
        }
    }

    fn store(&mut self, target: &Expr, later: &BTreeSet<String>) {
        match target {
            Expr::Name(name) => self.result |= later.contains(name.id.as_str()),
            Expr::Tuple(targets) => {
                for target in &targets.elts {
                    self.store(target, later);
                }
            }
            Expr::Attribute(attribute) => {
                self.result |= later.contains(&format!(".{}", attribute.attr));
                self.attributes.push(attribute.attr.to_string());
            }
            // `d["n"] = 0` shows where `d` is read afterwards.
            Expr::Subscript(item) => {
                if let Expr::Name(name) = item.value.as_ref() {
                    self.result |= later.contains(name.id.as_str());
                }
            }
            _ => {}
        }
    }

    /// Whether the test that makes the call can see the body run.
    fn to(&self, row: &CallRow, related: &[PythonRelatedCandidate<'_>]) -> bool {
        self.result
            || related
                .iter()
                .map(|candidate| candidate.test)
                .filter(|test| {
                    test.file == row.file
                        && (test.line..test.line + test.body_text.lines().count())
                            .contains(&row.line)
                })
                .any(|test| {
                    self.attributes.iter().any(|attribute| {
                        test.body_text.split('.').skip(1).any(|rest| {
                            rest.strip_prefix(attribute.as_str())
                                .is_some_and(|rest| !rest.starts_with(is_python_identifier_char))
                        })
                    })
                })
    }
}

/// Whether the arm the diff inserts on `line` is strict and its result shows
/// that it ran, so an input that enters it is all a test needs.
pub(super) fn entering_is_enough(line: usize, source: &str, owner: &PythonOwner) -> bool {
    parse_module_shared(&owner.file, source).is_ok_and(|module| {
        let Mod::Module(module) = module.as_ref() else {
            return false;
        };
        Arm::of(&module.body, source, owner, line)
            .is_some_and(|arm| arm.strict().is_some() && arm.shown().result)
    })
}

/// Python's `==` on two scalars. None for a pair this does not compare.
fn equal_values(left: &Value, right: &Value) -> Option<bool> {
    let number = |value: &Value| match value {
        Value::Int(value) => (value.unsigned_abs() <= 1 << 53).then_some(*value as f64),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        Value::Float(value) => Some(*value),
        _ => None,
    };
    match (left, right) {
        (Value::Str(left), Value::Str(right)) => Some(left == right),
        (Value::Str(_), Value::Int(_) | Value::Bool(_) | Value::Float(_))
        | (Value::Int(_) | Value::Bool(_) | Value::Float(_), Value::Str(_)) => Some(false),
        _ => {
            let (left, right) = (number(left)?, number(right)?);
            Some(left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal))
        }
    }
}

/// The strict comparisons that decide `test` on their own side of `and` /
/// `or`: the whole condition, or a direct operand of it. Under a `not`, in a
/// call or in a conditional expression, the boundary value may enter the arm.
fn plain_comparisons<'a>(test: &'a Expr, found: &mut Vec<&'a ast::ExprCompare>) {
    match test {
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::Lt | ast::CmpOp::Gt]) =>
        {
            found.push(compare);
        }
        Expr::BoolOp(operands) => {
            for operand in &operands.values {
                plain_comparisons(operand, found);
            }
        }
        _ => {}
    }
}

/// The input to ask for when no test call was read: the condition of the
/// inserted arm on `line` with its nearest entering value (`v == -1`), or the
/// condition itself. None when the arm is not read or not strict.
pub(in crate::analysis::language::python) fn asked_input(
    line: usize,
    source: &str,
    owner: &PythonOwner,
    related: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    let module = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let arm = Arm::of(&module.body, source, owner, line)?;
    let strict = arm.strict()?;
    let constants = super::unrebound_constants(owner, related);
    let entering = strict.entering(&constants);
    Some(
        entering
            .as_ref()
            .and_then(|entering| entering.values().next())
            .zip(entering.as_ref())
            .map_or_else(
                || arm.text(&arm.found.test).to_string(),
                |(value, entering)| format!("{} == {value}", entering.variable),
            ),
    )
}

/// Boundary evidence for the strict comparison of an inserted guard on the
/// 1-based `line` of `source`, or None when the arm is not read.
pub(super) fn evidence(
    line: usize,
    source: &str,
    owner: &PythonOwner,
    calls: &Calls<'_>,
    mut observed_values: Vec<ValueFact>,
    record_observed: &mut dyn FnMut(&CallRow),
) -> Option<Verdict> {
    let module = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let arm = Arm::of(&module.body, source, owner, line)?;
    let test = arm.found.test.as_ref();
    let strict = arm.strict()?;
    let condition = arm.text(test);
    let whole = matches!(test, Expr::Compare(_));
    let entering = strict.entering(calls.constants);
    let shown = arm.shown();
    let may_raise_first = arm.may_raise_first();
    let holds = |row: &CallRow| {
        if whole {
            let left = resolve_gate_operand(strict.left, row, calls.constants)?;
            let right = resolve_gate_operand(strict.right, row, calls.constants)?;
            // Python orders strings by code point, as Rust does.
            match (plain_string(&left), plain_string(&right)) {
                (Some(left), Some(right)) if strict.operator == "<" => Some(left < right),
                (Some(left), Some(right)) => Some(left > right),
                _ => compare(&left, strict.operator, &right),
            }
        } else {
            guard_condition_holds(owner, condition, line - 1, row, calls.constants, source)
        }
    };

    let mut observed = false;
    let mut unread = calls.gaps;
    let mut hidden = false;
    let mut same = false;
    let mut values = Vec::new();
    for row in calls.rows {
        let value = entering
            .as_ref()
            .and_then(|entering| resolve_gate_operand(entering.variable, row, calls.constants));
        values.extend(value.clone());
        let reached = if may_raise_first && expects_an_exception(row, calls.related) {
            None
        } else {
            arm.reached(owner, row, calls)
        };
        match (holds(row), reached) {
            (Some(false), _) | (_, Some(false)) => continue,
            (Some(true), Some(true)) => {}
            _ => {
                unread = true;
                continue;
            }
        }
        if !shown.to(row, calls.related) {
            hidden = true;
        } else if arm.tells(owner, row) == Some(false) {
            same = true;
        } else {
            observed = true;
            record_observed(row);
            observed_values.push(ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: row.text.clone(),
                value: match (&entering, value) {
                    (Some(entering), Some(value)) if whole => {
                        format!("{} == {value}", entering.variable)
                    }
                    _ => condition.to_string(),
                },
                context: ValueContext::FunctionArgument,
            });
        }
    }
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    if observed {
        return Some(Verdict {
            activation: BoundaryActivation::Observed,
            discriminator: Some(condition.to_string()),
            observed_values,
            reason: format!(
                "A strong related test call makes the added condition `{condition}` true"
            ),
        });
    }

    // The value to ask for: the nearest one that gets to the arm and whose
    // two results are not known to be the same.
    let mut all_same = false;
    let named = match (&entering, calls.rows.first()) {
        (Some(entering), Some(row)) => {
            let mut nearest = None;
            for value in entering.values() {
                let mut tried = (*row).clone();
                let Some(binding) = tried.bindings.get_mut(entering.variable) else {
                    nearest = Some(value);
                    break;
                };
                binding.value = value.to_string();
                if arm.reached(owner, &tried, calls) == Some(false) {
                    continue;
                }
                if arm.tells(owner, &tried) == Some(false) {
                    all_same = true;
                    continue;
                }
                nearest = Some(value);
                break;
            }
            all_same &= nearest.is_none();
            nearest
                .map(|value| value.to_string())
                // A call that already passes the value is turned away by the
                // rest of the condition or by an earlier branch.
                .filter(|value| !values.iter().any(|seen| seen == value))
                .map(|value| format!("{} == {value}", entering.variable))
        }
        _ => None,
    };
    let unplaced = calls.rows.iter().all(|row| {
        [strict.left, strict.right]
            .into_iter()
            .any(|operand| resolve_gate_operand(operand, row, calls.constants).is_none())
    });
    let withheld = unread || unplaced || hidden || all_same || calls.setup_side.is_some();
    let asked = named.unwrap_or_else(|| condition.to_string());
    let reason = if let Some(channel) = calls.setup_side {
        format!(
            "{channel}, so static evidence cannot determine whether a call there makes the added condition `{condition}` true"
        )
    } else if unplaced {
        format!(
            "static evidence cannot bind the added condition `{condition}` to a test input, so it cannot become a repair target"
        )
    } else if unread {
        format!(
            "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they make the added condition `{condition}` true"
        )
    } else if hidden {
        format!(
            "A strong related test call makes the added condition `{condition}` true, but the added body changes nothing `{}` returns or goes on to read, so static evidence cannot tell that the test checks it",
            owner.name
        )
    } else if all_same {
        format!(
            "The new and the old code return the same value for the inputs tried where the added condition `{condition}` holds"
        )
    } else {
        let observed = if values.is_empty() {
            String::new()
        } else {
            format!(
                "; observed {} values: {}",
                entering.as_ref().map_or("input", |found| found.variable),
                list_or_unresolved(values)
            )
        };
        if same {
            format!(
                "Every strong related test call that makes the added condition `{condition}` true gets the value it got before the change; `{asked}` gives a different one{observed}"
            )
        } else if asked == condition {
            format!(
                "No strong related test call makes the added condition `{condition}` true, so each runs the code it ran before the change{observed}"
            )
        } else {
            format!(
                "No strong related test call makes the added condition `{condition}` true, as `{asked}` does, so each runs the code it ran before the change{observed}"
            )
        }
    };
    Some(Verdict {
        activation: if unplaced {
            BoundaryActivation::UnplacedOperand
        } else {
            BoundaryActivation::Missing
        },
        discriminator: (!withheld).then_some(asked),
        observed_values,
        reason,
    })
}

/// What the calls establish, before the caller adds the calls it recorded.
pub(super) struct Verdict {
    activation: BoundaryActivation,
    discriminator: Option<String>,
    observed_values: Vec<ValueFact>,
    reason: String,
}

impl Verdict {
    pub(super) fn with_calls(self, observed_calls: ObservedCalls) -> PythonBoundaryEvidence {
        PythonBoundaryEvidence {
            activation: self.activation,
            observed_calls,
            discriminator: self.discriminator,
            observed_values: self.observed_values,
            reason: self.reason,
        }
    }
}
