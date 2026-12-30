//! An `if` / `elif` a change inserts with its whole body, whose comparison is
//! strict (`if v < 0:`), #21929.
//!
//! The boundary value of a strict comparison does not enter the new arm: with
//! `if v < 0: return 0` inserted, a test at `v == 0` passes on both versions.
//! This names an input that enters it (`v == -1`) and credits only a call that
//! has one.
//!
//! The reading engages when the arm is all new (`inserted_guard_lines`). At the
//! boundary of a guard wrapped around old code, or of one that spells out an
//! old conditional expression, the new version may skip code that used to run.
//! An inclusive comparison (`<=`, `>=`) keeps the equality rule for a new arm.
//! For an old body it also needs a call that skips that body (`wrapped`).
//!
//! A call is a witness when the whole condition holds for its arguments, every
//! condition decided before the header lets it get there, the body can show in
//! what the test reads (`flow`), and the new code does not return the value the
//! old code returned. RIPR-SPEC-0028 states the rule and its limits.

mod flow;
mod wrapped;

use super::super::guard_activation::name_rebound_in_owner;
use super::guarded_rebinding::owner_function;
use super::length_boundary::{can_leave, expects_an_exception};
use super::{
    Binding, BoundaryActivation, CallRow, ObservedCalls, PythonBoundaryEvidence,
    PythonModuleConstant, PythonOwner, PythonRelatedCandidate, ValueContext, ValueFact,
    is_python_identifier_char, list_or_unresolved, resolve_gate_operand, static_operand,
};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python::PythonTest;
use crate::analysis::language::python::connective_swap::{compare, plain_string};
use crate::analysis::language::python::constant_arithmetic;
use crate::analysis::language::python::guard_atoms::guard_condition_holds;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::module_value::Value;
use crate::analysis::language::python::sink_alignment::pattern_binds_name;
use crate::analysis::language::python::source_utils::SourceText;
use flow::Shown;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// How far past the bound a separating input is looked for.
const SEARCH: i128 = 8;

fn start_of(node: &impl Ranged) -> usize {
    usize::from(node.range().start())
}

fn end_of(node: &impl Ranged) -> usize {
    usize::from(node.range().end())
}

fn span(node: &impl Ranged) -> std::ops::Range<usize> {
    start_of(node)..end_of(node)
}

/// One-line `if` and `elif` headers, separated by what ran before the edit.
#[derive(Default)]
pub(in crate::analysis::language::python) struct InsertedGuards {
    pub whole: BTreeSet<usize>,
    pub wrapped: BTreeSet<usize>,
}

pub(in crate::analysis::language::python) fn inserted_guard_lines(
    source: Option<&str>,
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    old_source: Option<&str>,
) -> InsertedGuards {
    let mut found = InsertedGuards::default();
    let header = |text: &str| {
        let text = text.trim_start();
        ["if ", "if(", "elif ", "elif("]
            .iter()
            .any(|word| text.starts_with(word))
            && text.contains(['<', '>'])
    };
    let Some(source) = source.filter(|_| changed.added_lines.iter().any(|line| header(&line.text)))
    else {
        return found;
    };
    let Ok(module) = parse_module_shared(&changed.path, source) else {
        return found;
    };
    let Mod::Module(module) = module.as_ref() else {
        return found;
    };
    let prior = std::cell::LazyCell::new(|| wrapped::Previous::read(old_source?, changed));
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
    // A removed comment or blank line is no old code.
    let old = |line: &usize| {
        counterparts.get(line).is_some_and(|removed| {
            let text = removed.text.trim();
            !text.is_empty() && !text.starts_with('#')
        })
    };
    let new = |line: usize| added_line(line) && !old(&line);
    // The code line each removed line became. A comment or a blank line is no
    // successor of one.
    let successor: BTreeMap<usize, &str> = counterparts
        .iter()
        .filter_map(|(line, removed)| Some((removed.line, code(*line)?)))
        .collect();
    // The functions that were there before, as (first line, last line).
    let mut functions = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        let (body, end) = match stmt {
            Stmt::FunctionDef(function) => (&function.body, function.range().end()),
            Stmt::AsyncFunctionDef(function) => (&function.body, function.range().end()),
            _ => return,
        };
        if let Some(first) = body.first() {
            functions.push((
                text.line_for_offset(start_of(first)),
                text.line_for_offset(usize::from(end)),
            ));
        }
    });
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::If(arm) = stmt else {
            return;
        };
        let Some(closing) = arm.body.last() else {
            return;
        };
        let start = text.line_for_offset(start_of(arm.test.as_ref()));
        let test_end = text.line_for_offset(end_of(arm.test.as_ref()));
        let end = text.line_for_offset(end_of(closing));
        let chain_end = text.line_for_offset(end_of(arm));
        if start != test_end || !added_line(start) {
            return;
        }
        if wrapped::old_body(arm, &text, changed, &added, start, || prior.as_ref()) {
            found.wrapped.insert(start);
            return;
        }
        if !new(start)
            || !(start + 1..=end).all(|line| new(line) || code(line).is_none())
            || ((end + 1..=chain_end).any(added_line)
                && !(new_chain(&arm.orelse)
                    && (end + 1..=chain_end).all(|line| new(line) || code(line).is_none())))
        {
            return;
        }
        let Some((first, last)) = functions
            .iter()
            .filter(|(first, last)| (*first..=*last).contains(&start))
            .max()
            .copied()
        else {
            return;
        };
        // A function the change adds had no old code to run.
        let def = (1..first)
            .rev()
            .find(|line| code(*line).is_some_and(|line| line.starts_with("def ")));
        if def.is_some_and(new) {
            return;
        }
        // Old code that stood where the arm stands, or that moved into it,
        // ran for the inputs the condition now turns away.
        let mut run_start = start;
        while run_start > 1 && added_line(run_start - 1) {
            run_start -= 1;
        }
        let condition = code(start).unwrap_or_default();
        let names: BTreeSet<&str> = words(condition)
            .filter(|word| {
                !word.starts_with(|ch: char| ch.is_ascii_digit())
                    && !["if", "elif", "and", "or", "not", "is", "in", "None", "len"].contains(word)
            })
            .collect();
        let replaced = changed.removed_lines.iter().any(|removed| {
            let text = removed.text.trim();
            if text.is_empty() || text.starts_with('#') {
                return false;
            }
            let successor = successor.get(&removed.line);
            let stood_here = (run_start..=end + 1).contains(&removed.new_side_line)
                && (successor.is_none() || chooses(text));
            let here = (first..=last + 1).contains(&removed.new_side_line);
            let moved = here && (start + 1..=end).any(|line| code(line) == Some(text));
            // The old spelling of this comparison, elsewhere in the function.
            let compared = here
                && text.contains(['<', '>'])
                && !successor.is_some_and(|line| line.contains(['<', '>']))
                && words(text).any(|word| names.contains(word));
            stood_here || moved || compared
        });
        if !replaced {
            found.whole.insert(start);
        }
    });
    found
}

/// Whether the rest of a chain is `elif` arms with no closing `else`, so a
/// call that enters none of them runs what it ran without the chain.
fn new_chain(orelse: &[Stmt]) -> bool {
    match orelse {
        [Stmt::If(next)] => next.orelse.is_empty() || new_chain(&next.orelse),
        _ => false,
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| !word.is_empty())
}

/// Whether an old line picks a value or a path by comparing, as a guard does.
fn chooses(text: &str) -> bool {
    text.contains(['<', '>'])
        || text.contains(" if ")
        || text.starts_with("if ")
        || text.starts_with("elif ")
        || ["min(", "max(", "abs("]
            .iter()
            .any(|call| text.contains(call))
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
        (0..SEARCH).map(|step| self.bound + if self.up { step } else { -step })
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
    /// A wrapper needs positive reach for both inputs and resolves any
    /// following elif against the same constants as its own guard.
    wrapped_constants: Option<&'a [PythonModuleConstant]>,
    /// A local's initial value may be assigned immediately before the guard.
    previous: Option<&'a Stmt>,
    /// For a wrapper, the statement after the chain. A strict arm considers
    /// only the next statement in its own block when it has no alternative.
    next: Option<&'a Stmt>,
    /// What a call that falls out of the arm goes on with, block by block.
    after: Vec<flow::After<'a>>,
    /// The conditions decided before the header. None when an earlier
    /// statement may leave in a way not read.
    path: Option<Vec<Step<'a>>>,
}

/// A condition decided before the header.
struct Step<'a> {
    test: &'a Expr,
    /// The result that lets a call go on to the header.
    needed: bool,
    /// The other result raises, so a call that returned went on.
    raises: bool,
}

/// The condition's immediate neighbors in its own block.
struct Located<'a> {
    found: &'a ast::StmtIf,
    previous: Option<&'a Stmt>,
    next: Option<&'a Stmt>,
}

/// Find the `if` whose condition starts on `line`. `after` collects the
/// statements after it and after each enclosing block.
fn find_arm<'a>(
    body: &'a [Stmt],
    line: usize,
    text: &SourceText<'_>,
    after: &mut Vec<flow::After<'a>>,
) -> Option<Located<'a>> {
    for (index, stmt) in body.iter().enumerate() {
        let rest = &body[index + 1..];
        let inner = match stmt {
            Stmt::If(found) => {
                if text.line_for_offset(start_of(found.test.as_ref())) == line {
                    after.push(flow::After::Block(rest));
                    return Some(Located {
                        found,
                        previous: body[..index].last(),
                        next: rest.first(),
                    });
                }
                find_arm(&found.body, line, text, after)
                    .or_else(|| find_arm(&found.orelse, line, text, after))
            }
            Stmt::With(with) => find_arm(&with.body, line, text, after),
            Stmt::Try(tried) => {
                let outside = after.len();
                if let Some(inner) = find_arm(&tried.body, line, text, after) {
                    let body = after.split_off(outside);
                    after.push(flow::After::Try(body, tried));
                    Some(inner)
                } else {
                    let inner = find_arm(&tried.orelse, line, text, after);
                    if inner.is_some() {
                        after.push(flow::After::Finally(&tried.finalbody));
                    }
                    inner
                }
            }
            _ => None,
        };
        if inner.is_some() {
            after.push(flow::After::Block(rest));
            return inner;
        }
    }
    None
}

/// The conditions a call is put to before the arm at byte `start`, appended to
/// `path`: the enclosing arms, the earlier arms of a chain, and earlier checks
/// that leave. None when an earlier statement may leave in another way.
fn steps_to<'a>(body: &'a [Stmt], start: usize, path: &mut Vec<Step<'a>>) -> Option<()> {
    for stmt in body {
        let range = span(stmt);
        let encloses = range.contains(&start);
        match stmt {
            Stmt::If(found) if start_of(found.test.as_ref()) == start => return Some(()),
            Stmt::If(found) if encloses => {
                let within = found.body.iter().any(|stmt| span(stmt).contains(&start));
                path.push(Step {
                    test: &found.test,
                    needed: within,
                    raises: !within && only_raises(&found.body),
                });
                let inner = if within { &found.body } else { &found.orelse };
                return steps_to(inner, start, path);
            }
            Stmt::With(with) if encloses => return steps_to(&with.body, start, path),
            Stmt::Try(tried) if encloses => {
                let first = tried.orelse.first().map(|stmt| stmt.range().start());
                if first.is_none_or(|first| start < usize::from(first)) {
                    return steps_to(&tried.body, start, path);
                }
                if can_leave(&tried.body) {
                    return None;
                }
                return steps_to(&tried.orelse, start, path);
            }
            _ if encloses => return None,
            Stmt::If(found)
                if found.orelse.is_empty()
                    && matches!(found.body.last(), Some(Stmt::Return(_) | Stmt::Raise(_))) =>
            {
                path.push(Step {
                    test: &found.test,
                    needed: false,
                    raises: only_raises(&found.body),
                });
            }
            Stmt::Assert(check) => path.push(Step {
                test: &check.test,
                needed: true,
                raises: true,
            }),
            _ if can_leave(std::slice::from_ref(stmt)) => return None,
            _ => {}
        }
    }
    None
}

/// Whether running `body` always ends in an exception.
fn only_raises(body: &[Stmt]) -> bool {
    let mut returns = false;
    visit_statements(body, &mut |stmt| returns |= matches!(stmt, Stmt::Return(_)));
    !returns && matches!(body.last(), Some(Stmt::Raise(_)))
}

impl<'a> Arm<'a> {
    fn of(
        module: &'a [Stmt],
        source: &'a str,
        owner: &PythonOwner,
        line: usize,
        wrapped_constants: Option<&'a [PythonModuleConstant]>,
    ) -> Option<Self> {
        let function = owner_function(module, source, owner)?;
        let text = SourceText::new(source);
        let mut after = Vec::new();
        let Located {
            found,
            previous,
            next,
        } = find_arm(&function.body, line, &text, &mut after)?;
        // The final elif may continue after the enclosing chain. Follow
        // empty enclosing blocks, stopping at try/finally.
        let next = if wrapped_constants.is_some() {
            next.or_else(|| {
                after
                    .iter()
                    .map_while(|step| match step {
                        flow::After::Block(rest) => Some(*rest),
                        _ => None,
                    })
                    .find_map(|rest| rest.first())
            })
        } else {
            next.filter(|_| found.orelse.is_empty())
        };
        let mut path = Vec::new();
        let start = start_of(found.test.as_ref());
        let reached = steps_to(&function.body, start, &mut path).is_some();
        Some(Self {
            source,
            function,
            found,
            wrapped_constants,
            previous,
            next,
            after,
            path: reached.then_some(path),
        })
    }

    fn text(&self, expr: &Expr) -> &'a str {
        self.source.get(span(expr)).unwrap_or_default()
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
        let raising = expects_an_exception(row, calls.related);
        if raising && self.may_raise_first() && !self.raise_is_pinned(row, calls.related, false) {
            return None;
        }
        let mut read = Some(true);
        for step in self.path.as_ref()? {
            let test = step.test;
            let at = self.source[..start_of(test)].matches('\n').count();
            match guard_condition_holds(
                owner,
                self.text(test),
                at,
                row,
                calls.constants,
                self.source,
            ) {
                Some(holds) if holds == step.needed => {}
                Some(_) => return Some(false),
                // The test reads what the call returned.
                None if step.raises && !raising => {}
                None => read = None,
            }
        }
        read
    }

    /// Whether the test expects the message the inserted body raises, and no
    /// other code of the function spells it. `match=` is a regex, so with
    /// `plain` it has to be one literal free of regex syntax: `too.big` also
    /// accepts `too big`.
    fn raise_is_pinned(
        &self,
        row: &CallRow,
        related: &[PythonRelatedCandidate<'_>],
        plain: bool,
    ) -> bool {
        let within = |start: usize, end: usize| self.source.get(start..end).unwrap_or_default();
        let header = start_of(self.found.test.as_ref());
        let above = within(start_of(self.function), header);
        let end = self.found.body.last().map_or(header, end_of);
        let below = within(end, end_of(self.function));
        let body = self.found.body.first().zip(self.found.body.last());
        let body = body.map_or("", |(first, last)| within(start_of(first), end_of(last)));
        calling_tests(row, related).any(|test| {
            expected_messages(&test.body_text, row.line.saturating_sub(test.line))
                .into_iter()
                .filter_map(|rest| {
                    let rest = rest.trim_start_matches('r');
                    let quote = rest.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
                    rest[1..].split_once(quote)
                })
                .any(|(message, after)| {
                    let whole = after.trim_start().starts_with([',', ')'])
                        && !message.contains(|ch| r"\.^$*+?{}[]|()".contains(ch));
                    !message.is_empty()
                        && (whole || !plain)
                        && body.contains(message)
                        && ![above, below].iter().any(|text| text.contains(message))
                })
        })
    }

    /// Whether a statement before the header may raise on its own.
    fn may_raise_first(&self) -> bool {
        fn plain(expr: &Expr) -> bool {
            match expr {
                Expr::Constant(_) | Expr::Name(_) => true,
                Expr::UnaryOp(unary) => matches!(unary.operand.as_ref(), Expr::Constant(_)),
                Expr::List(items) => items.elts.iter().all(plain),
                Expr::Tuple(items) => items.elts.iter().all(plain),
                Expr::Dict(items) => {
                    items
                        .keys
                        .iter()
                        .flatten()
                        .all(|key| matches!(key, Expr::Constant(_)))
                        && items.keys.iter().all(Option::is_some)
                        && items.values.iter().all(plain)
                }
                _ => false,
            }
        }
        fn steps(body: &[Stmt], start: usize) -> bool {
            body.iter()
                .take_while(|stmt| start_of(*stmt) < start)
                .any(|stmt| match stmt {
                    Stmt::Expr(expr) => !matches!(expr.value.as_ref(), Expr::Constant(_)),
                    Stmt::Assign(assign) => !plain(&assign.value),
                    // Its condition is a step of the path.
                    Stmt::If(found) => {
                        end_of(found) > start
                            && start_of(found.test.as_ref()) != start
                            && (steps(&found.body, start) || steps(&found.orelse, start))
                    }
                    Stmt::Pass(_) | Stmt::Assert(_) => false,
                    _ => true,
                })
        }
        steps(&self.function.body, start_of(self.found.test.as_ref()))
    }

    /// Whether the test that makes the call can see the body run. An added
    /// assertion shows only to a test that expects its message.
    fn shows(&self, shown: &Shown, row: &CallRow, related: &[PythonRelatedCandidate<'_>]) -> bool {
        shown.to(row, related) || (shown.asserts && self.raise_is_pinned(row, related, false))
    }

    /// What the caller can see of a run of the body.
    fn shown(&self) -> Shown {
        let mut own = flow::stored_names(&self.function.body);
        own.extend(parameters(self.function).map(str::to_string));
        flow::shown(self.source, &own, &self.found.body, &self.after)
    }

    /// Compare entering and skipping an arm that returns or rebinds one
    /// name. For a wrapper, entering the arm runs the old body. Each path
    /// can return directly or continue to the return after the condition.
    fn results(
        &self,
        owner: &PythonOwner,
        row: &CallRow,
        filled: Option<Filled<'_>>,
    ) -> Option<(Value, Value)> {
        let (other, fallback) = if let Some(constants) = self.wrapped_constants {
            wrapped::alternative(self, owner, row, constants)?
        } else {
            (self.next?, None)
        };
        let Stmt::Return(next) = other else {
            return None;
        };
        let [body] = self.found.body.as_slice() else {
            return None;
        };
        let arm = span(self.found);
        let mut stored = BTreeSet::new();
        visit_exprs_in_statements(&self.function.body, &mut |expr| {
            if let Expr::Name(name) = expr
                && !matches!(name.ctx, ExprContext::Load)
                && !arm.contains(&start_of(name))
            {
                stored.insert(name.id.to_string());
            }
        });
        // The arm itself may rebind the parameter: the call's value holds up
        // to it.
        let bindings: Vec<(String, Value)> = row
            .bindings
            .iter()
            .filter(|(name, _)| {
                owner.term_facts.is_stable_parameter(name)
                    || filled.is_some_and(|filled| filled.parameter == name.as_str())
                    || (matches!(body, Stmt::Assign(_)) && !stored.contains(name.as_str()))
            })
            .filter_map(|(name, binding)| {
                let put = filled
                    .filter(|filled| filled.parameter == name.as_str())
                    .and_then(|filled| filled.value);
                let value = put.map_or(binding.value.as_str(), |value| self.text(value));
                Some((name.clone(), constant_arithmetic::literal(value)?))
            })
            .collect();
        let next = next.value.as_deref()?;
        let returns_same = match filled {
            Some(Filled {
                parameter,
                value: Some(value),
            }) => returns_filled(body, next, parameter, value),
            _ => self.returns_empty(body, next, row),
        };
        if self.returns_alike(Some(other)) || returns_same {
            return Some((Value::Bool(true), Value::Bool(true)));
        }
        let assigned = |assign: &ast::StmtAssign, returned: &Expr| {
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return None;
            };
            let value = computed(&assign.value, &bindings)?;
            let mut changed = bindings.clone();
            changed.retain(|(name, _)| name != target.id.as_str());
            changed.push((target.id.to_string(), value));
            computed(returned, &changed)
        };
        let old = match fallback {
            Some(assign) => assigned(assign, next)?,
            None => computed(next, &bindings)?,
        };
        let new = match body {
            Stmt::Return(new) => computed(new.value.as_deref()?, &bindings)?,
            // The selected arm continues after the chain even when the
            // skipped path has its own early return.
            Stmt::Assign(assign) => {
                let Stmt::Return(after) = self.next? else {
                    return None;
                };
                assigned(assign, after.value.as_deref()?)?
            }
            _ => return None,
        };
        Some((new, old))
    }

    /// Whether the body returns what the next statement returns, word for word.
    fn returns_alike(&self, other: Option<&Stmt>) -> bool {
        let value = |stmt: Option<&Stmt>| match stmt {
            Some(Stmt::Return(found)) => found.value.as_deref().map(|value| self.text(value)),
            _ => None,
        };
        self.found.body.len() == 1
            && value(self.found.body.first()).is_some_and(|new| value(other) == Some(new))
    }

    /// `return []` above `return items`, for a call that passes no item.
    fn returns_empty(&self, body: &Stmt, next: &Expr, row: &CallRow) -> bool {
        let Stmt::Return(new) = body else {
            return false;
        };
        let empty = match new.value.as_deref() {
            Some(Expr::List(items)) => items.elts.is_empty(),
            Some(Expr::Tuple(items)) => items.elts.is_empty(),
            _ => false,
        };
        empty && matches!(next, Expr::Name(name) if row.lengths.get(name.id.as_str()) == Some(&0))
    }

    /// Whether the call gets different values from the new and the old code.
    /// None when they are not both computed.
    fn tells(
        &self,
        owner: &PythonOwner,
        row: &CallRow,
        filled: Option<Filled<'_>>,
    ) -> Option<bool> {
        let (new, old) = self.results(owner, row, filled)?;
        Some(!equal_values(&new, &old)?)
    }
}

/// Whether the body returns the very value the owner fills in for `parameter`
/// and the next statement returns `parameter`.
fn returns_filled(body: &Stmt, next: &Expr, parameter: &str, value: &Expr) -> bool {
    let Stmt::Return(new) = body else {
        return false;
    };
    matches!(next, Expr::Name(name) if name.id.as_str() == parameter)
        && new
            .value
            .as_deref()
            .and_then(display)
            .is_some_and(|new| display(value) == Some(new))
}

/// The type and the constants of a list or tuple display, `list()` or
/// `tuple()`, or a string.
fn display(expr: &Expr) -> Option<(&str, Vec<&ast::Constant>)> {
    fn constants(items: &[Expr]) -> Option<Vec<&ast::Constant>> {
        items
            .iter()
            .map(|item| match item {
                Expr::Constant(constant) => Some(&constant.value),
                _ => None,
            })
            .collect()
    }
    match expr {
        Expr::List(list) => Some(("list", constants(&list.elts)?)),
        Expr::Tuple(tuple) => Some(("tuple", constants(&tuple.elts)?)),
        Expr::Constant(constant) => Some(("constant", vec![&constant.value])),
        Expr::Call(call) if call.args.is_empty() && call.keywords.is_empty() => {
            match call.func.as_ref() {
                Expr::Name(name) => Some((name.id.as_str(), Vec::new())),
                _ => None,
            }
        }
        _ => None,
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

/// The text after `match=` on line `at` of a test and in the header of every
/// `with` block that holds the line.
fn expected_messages<'a>(test: &'a str, at: usize) -> Vec<&'a str> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let lines: Vec<&str> = test.lines().take(at + 1).collect();
    let mut inner = usize::MAX;
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate().rev() {
        let code = line.trim_start();
        let own = index == at;
        if code.is_empty() || (!own && indent(line) >= inner) {
            continue;
        }
        // A header over several lines closes with `):` where it opened.
        inner = indent(line) + usize::from(code.starts_with(')'));
        if own || code.starts_with("with ") {
            let mut header = lines[index..].iter();
            let end = header.position(|line| line.trim_end().ends_with(':'));
            let header = &lines[index..=index + end.unwrap_or(0)];
            let message = |line: &&'a str| line.split_once("match=").map(|(_, rest)| rest);
            found.extend(header.iter().filter_map(message));
        }
    }
    found
}

/// The related tests whose body holds the call.
fn calling_tests<'a>(
    row: &'a CallRow,
    related: &'a [PythonRelatedCandidate<'a>],
) -> impl Iterator<Item = &'a PythonTest> {
    related
        .iter()
        .map(|candidate| candidate.test)
        .filter(move |test| {
            test.file == row.file
                && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
        })
}

impl Shown {
    /// Whether the test that makes the call can see the body run: the result
    /// shows it, or the test asserts on a stored attribute from the call on.
    fn to(&self, row: &CallRow, related: &[PythonRelatedCandidate<'_>]) -> bool {
        let reads = |line: &str| {
            self.attributes.iter().any(|attribute| {
                line.split('.').skip(1).any(|rest| {
                    rest.strip_prefix(attribute.as_str())
                        .is_some_and(|rest| !rest.starts_with(is_python_identifier_char))
                })
            })
        };
        self.result
            || calling_tests(row, related).any(|test| {
                // Brackets an assertion leaves open carry it to the next line.
                let mut open = 0;
                test.body_text
                    .lines()
                    .skip(row.line.saturating_sub(test.line))
                    .any(|line| {
                        if open <= 0
                            && !line.trim_start().starts_with("assert")
                            && !line.contains(".assert")
                        {
                            return false;
                        }
                        open = open.max(0) + line.matches(['(', '[', '{']).count() as i64
                            - line.matches([')', ']', '}']).count() as i64;
                        reads(line)
                    })
            })
    }
}

/// A parameter whose missing value the owner fills in above the arm.
#[derive(Clone, Copy)]
pub(super) struct Filled<'a> {
    pub(super) parameter: &'a str,
    /// The value put in place of the one the call passes, when it is replaced.
    pub(super) value: Option<&'a Expr>,
}

/// The strict length guard the diff inserts on a line: an input that enters it
/// is all a test needs.
pub(super) struct EnteringLength<'a> {
    arm: Arm<'a>,
    shown: Shown,
}

impl<'a> EnteringLength<'a> {
    pub(super) fn read(
        module: &'a Mod,
        line: usize,
        source: &'a str,
        owner: &PythonOwner,
    ) -> Option<Self> {
        let Mod::Module(module) = module else {
            return None;
        };
        let arm = Arm::of(&module.body, source, owner, line, None)?;
        arm.strict()?;
        let shown = arm.shown();
        Some(Self { arm, shown })
    }

    /// Whether a call that enters the arm gets the value the old code
    /// returned, or its test cannot see the body. `filled` is the parameter
    /// whose missing value the owner fills in.
    pub(super) fn tells_nothing(
        &self,
        owner: &PythonOwner,
        row: &CallRow,
        filled: Option<Filled<'_>>,
        related: &[PythonRelatedCandidate<'_>],
    ) -> bool {
        !self.arm.shows(&self.shown, row, related)
            || self.arm.tells(owner, row, filled) == Some(false)
    }

    /// Whether no length would help: nothing shows the body, or both returns
    /// are spelled alike.
    pub(super) fn helps_no_length(&self) -> bool {
        (!self.shown.result && self.shown.attributes.is_empty())
            || self.arm.returns_alike(self.arm.next)
    }
}

/// The value of `expr`, with `min` and `max` of plain arguments read too: the
/// usual spelling of the clamp a redundant guard repeats.
fn computed(expr: &Expr, bindings: &[(String, Value)]) -> Option<Value> {
    if let Expr::Call(call) = expr
        && let Expr::Name(function) = call.func.as_ref()
        && let Some(largest) = match function.id.as_str() {
            "max" => Some(true),
            "min" => Some(false),
            _ => None,
        }
        && call.keywords.is_empty()
        && call.args.len() > 1
    {
        let mut picked: Option<(f64, Value)> = None;
        for argument in &call.args {
            let value = computed(argument, bindings)?;
            let number = number(&value)?;
            let better = picked.as_ref().is_none_or(|(best, _)| {
                if largest {
                    number > *best
                } else {
                    number < *best
                }
            });
            if better {
                picked = Some((number, value));
            }
        }
        return picked.map(|(_, value)| value);
    }
    constant_arithmetic::run(expr, bindings)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(value) => (value.unsigned_abs() <= 1 << 53).then_some(*value as f64),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        Value::Float(value) => Some(*value),
        _ => None,
    }
}

/// Python's `==` on two scalars. None for a pair this does not compare.
fn equal_values(left: &Value, right: &Value) -> Option<bool> {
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

/// Whether the whole condition of `arm` holds for the call.
fn holds(
    arm: &Arm<'_>,
    strict: &Strict<'_>,
    owner: &PythonOwner,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let test = arm.found.test.as_ref();
    if !matches!(test, Expr::Compare(_)) {
        let at = arm.source[..start_of(test)].matches('\n').count();
        return guard_condition_holds(owner, arm.text(test), at, row, constants, arm.source);
    }
    let left = resolve_gate_operand(strict.left, row, constants)?;
    let right = resolve_gate_operand(strict.right, row, constants)?;
    // Python orders strings by code point, as Rust does.
    match (plain_string(&left), plain_string(&right)) {
        (Some(left), Some(right)) if strict.operator == "<" => Some(left < right),
        (Some(left), Some(right)) => Some(left > right),
        _ => compare(&left, strict.operator, &right),
    }
}

/// The value to ask for.
#[derive(Default)]
struct Nearest {
    value: Option<i128>,
    /// Whether the whole condition is read to hold for it.
    holds: bool,
    /// Values were found that enter the arm, and each gets the old result.
    all_same: bool,
}

/// The nearest value past the bound for which nothing read says that the call
/// misses the arm or gets the old result. `like` is the call to vary.
fn nearest(
    arm: &Arm<'_>,
    strict: &Strict<'_>,
    entering: &Entering<'_>,
    owner: &PythonOwner,
    like: &CallRow,
    calls: &Calls<'_>,
) -> Nearest {
    let mut found = Nearest::default();
    for value in entering.values() {
        let mut tried = like.clone();
        let Some(binding) = tried.bindings.get_mut(entering.variable) else {
            if arm.wrapped_constants.is_some() {
                break;
            }
            found.value = Some(value);
            found.holds = matches!(arm.found.test.as_ref(), Expr::Compare(_));
            break;
        };
        binding.value = value.to_string();
        let held = holds(arm, strict, owner, &tried, calls.constants);
        let reach = arm.reached(owner, &tried, calls);
        if held == Some(false)
            || reach == Some(false)
            || (arm.wrapped_constants.is_some() && reach.is_none())
        {
            continue;
        }
        if arm.tells(owner, &tried, None) == Some(false) {
            found.all_same = true;
            continue;
        }
        // The rest of the condition is not read: only the whole of it says what
        // to pass.
        if held.is_some() {
            found.value = Some(value);
            found.holds = true;
        }
        break;
    }
    found.all_same &= found.value.is_none();
    found
}

/// The inputs to ask for when no strong test call was read. A new strict
/// arm needs one entering value. A wrapper needs a call on each side.
pub(in crate::analysis::language::python) fn asked_input(
    line: usize,
    wrapped: bool,
    source: &str,
    owner: &PythonOwner,
    related: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    let module = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let constants = super::unrebound_constants(owner, related);
    let arm = Arm::of(
        &module.body,
        source,
        owner,
        line,
        wrapped.then_some(&constants),
    )?;
    let wrapper = wrapped
        .then(|| wrapped::Wrapper::read(&arm, &constants))
        .flatten();
    let strict = if let Some(wrapper) = &wrapper {
        &wrapper.skip
    } else {
        &arm.strict()?
    };
    if hides_a_binding(source, owner, line) {
        return None;
    }
    let shown = arm.shown();
    if !shown.result && shown.attributes.is_empty() {
        return Some(String::new());
    }
    let condition = arm.text(&arm.found.test).to_string();
    let Some(entering) = strict.entering(&constants) else {
        return Some(condition);
    };
    // A call that passes the compared parameter and nothing else.
    let mut like = CallRow {
        expansion: None,
        file: owner.file.clone(),
        line,
        text: String::new(),
        bindings: BTreeMap::new(),
        elements: BTreeMap::new(),
        dict_keys: BTreeMap::new(),
        lengths: BTreeMap::new(),
        call_start: None,
    };
    if parameters(arm.function).any(|name| name == entering.variable) {
        like.bindings.insert(
            entering.variable.to_string(),
            Binding {
                value: String::new(),
                from_default: false,
            },
        );
    }
    let calls = Calls {
        rows: &[],
        gaps: false,
        setup_side: None,
        constants: &constants,
        related: &[],
    };
    if let Some(wrapper) = &wrapper {
        return Some(
            wrapper
                .ask(&arm, owner, &calls, &like, false, false)
                .unwrap_or_default(),
        );
    }
    let found = nearest(&arm, strict, &entering, owner, &like, &calls);
    Some(found.value.map_or(condition, |value| {
        format!("{} == {value}", entering.variable)
    }))
}

/// Boundary evidence for a new guard on the 1-based `line` of `source`,
/// or None when the arm is not read.
pub(super) fn evidence(
    line: usize,
    wrapped: bool,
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
    let arm = Arm::of(
        &module.body,
        source,
        owner,
        line,
        wrapped.then_some(calls.constants),
    )?;
    if wrapped {
        let guard = wrapped::Wrapper::read(&arm, calls.constants)?;
        return Some(guard.evidence(&arm, owner, calls, observed_values, record_observed));
    }
    let test = arm.found.test.as_ref();
    let strict = arm.strict()?;
    let condition = arm.text(test);
    let whole = matches!(test, Expr::Compare(_));
    let entering = strict.entering(calls.constants);
    let shown = arm.shown();

    let mut observed = false;
    let mut pinned_raises = BTreeSet::new();
    let mut unread = calls.gaps;
    // Asking for an input would not help a test that cannot see the body.
    let mut hidden = !shown.result && shown.attributes.is_empty();
    let mut same = false;
    let mut values = Vec::new();
    for row in calls.rows {
        let value = entering
            .as_ref()
            .and_then(|entering| resolve_gate_operand(entering.variable, row, calls.constants));
        values.extend(value.clone());
        let held = holds(&arm, &strict, owner, row, calls.constants);
        match (held, arm.reached(owner, row, calls)) {
            (Some(false), _) | (_, Some(false)) => continue,
            (Some(true), Some(true)) => {}
            _ => {
                unread = true;
                continue;
            }
        }
        if !arm.shows(&shown, row, calls.related) {
            hidden = true;
        } else if arm.tells(owner, row, None) == Some(false) {
            same = true;
        } else {
            observed = true;
            record_observed(row);
            if arm.raise_is_pinned(row, calls.related, true) {
                pinned_raises.insert((row.file.clone(), row.line));
            }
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
            pinned_raises,
            reason: format!(
                "A strong related test call makes the added condition `{condition}` true"
            ),
        });
    }

    // The value to ask for: the nearest one that gets to the arm and whose
    // two results are not known to be the same.
    let found = match (&entering, calls.rows.first()) {
        (Some(entering), Some(row)) => nearest(&arm, &strict, entering, owner, row, calls),
        _ => Nearest::default(),
    };
    let all_same = found.all_same;
    let named = entering
        .as_ref()
        .zip(found.value)
        .and_then(|(entering, value)| {
            let value = value.to_string();
            // A call that already passes the value is turned away by the rest of
            // the condition or by an earlier branch.
            (!values.contains(&value)).then(|| format!("{} == {value}", entering.variable))
        });
    let unplaced = !calls.rows.is_empty()
        && calls.rows.iter().all(|row| {
            [strict.left, strict.right]
                .into_iter()
                .any(|operand| resolve_gate_operand(operand, row, calls.constants).is_none())
        });
    let withheld = calls.setup_side.is_some()
        || (!calls.rows.is_empty() && (unread || unplaced || hidden || all_same));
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
            "Some strong related calls have inputs, or run code above the condition, that static evidence does not read, so it cannot determine whether they make the added condition `{condition}` true"
        )
    } else if hidden {
        format!(
            "static evidence cannot tell that the added body changes what a test that makes `{condition}` true checks"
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
        } else if asked == condition || !found.holds {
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
        pinned_raises,
        reason,
    })
}

/// What the calls establish, before the caller adds the calls it recorded.
pub(super) struct Verdict {
    activation: BoundaryActivation,
    discriminator: Option<String>,
    observed_values: Vec<ValueFact>,
    pinned_raises: BTreeSet<(std::path::PathBuf, usize)>,
    reason: String,
}

impl Verdict {
    pub(super) fn with_calls(self, mut observed_calls: ObservedCalls) -> PythonBoundaryEvidence {
        observed_calls.pinned_raises = self.pinned_raises;
        PythonBoundaryEvidence {
            activation: self.activation,
            observed_calls,
            discriminator: self.discriminator,
            observed_values: self.observed_values,
            reason: self.reason,
        }
    }
}

/// Whether the owner may bind the parameter `name` above the guard on `line`,
/// from the syntax tree: a line of text neither tells `round(v, 2)` from a
/// tuple target nor shows a target that spans lines.
pub(super) fn binds_above(source: &str, owner: &PythonOwner, line: usize, name: &str) -> bool {
    let Ok(module) = parse_module_shared(&owner.file, source) else {
        return true;
    };
    let Mod::Module(module) = module.as_ref() else {
        return true;
    };
    let text = SourceText::new(source);
    let mut after = Vec::new();
    let Some((function, start)) =
        owner_function(&module.body, source, owner).and_then(|function| {
            let arm = find_arm(&function.body, line, &text, &mut after)?;
            Some((function, start_of(arm.found.test.as_ref())))
        })
    else {
        return true;
    };
    // A walrus binds wherever it stands.
    let above = source.get(start_of(function)..start).unwrap_or_default();
    let mut binds = above.match_indices(":=").any(|(at, _)| {
        above[..at]
            .trim_end()
            .strip_suffix(name)
            .is_some_and(|before| !before.ends_with(is_python_identifier_char))
    });
    // The names a comprehension binds are its own.
    let mut own = Vec::new();
    let mut stores = Vec::new();
    visit_exprs_in_statements(&function.body, &mut |expr| match expr {
        Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_) | Expr::GeneratorExp(_) => {
            own.push(span(expr));
        }
        Expr::Name(bound)
            if bound.id.as_str() == name && !matches!(bound.ctx, ExprContext::Load) =>
        {
            stores.push(start_of(bound));
        }
        _ => {}
    });
    binds |= stores
        .iter()
        .any(|at| *at < start && !own.iter().any(|range| range.contains(at)));
    visit_statements(&function.body, &mut |stmt| {
        if start_of(stmt) >= start {
            return;
        }
        let alias = |alias: &ast::Alias| {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name);
            bound.split('.').next() == Some(name) || bound.as_str() == "*"
        };
        binds |= match stmt {
            Stmt::Try(tried) => tried.handlers.iter().any(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                handler
                    .name
                    .as_ref()
                    .is_some_and(|bound| bound.as_str() == name)
            }),
            Stmt::Match(choice) => choice
                .cases
                .iter()
                .any(|case| pattern_binds_name(&case.pattern, name)),
            Stmt::Import(import) => import.names.iter().any(alias),
            Stmt::ImportFrom(import) => import.names.iter().any(alias),
            Stmt::FunctionDef(inner) => inner.name.as_str() == name,
            Stmt::AsyncFunctionDef(inner) => inner.name.as_str() == name,
            Stmt::ClassDef(inner) => inner.name.as_str() == name,
            Stmt::Global(outer) => outer.names.iter().any(|outer| outer.as_str() == name),
            Stmt::Nonlocal(outer) => outer.names.iter().any(|outer| outer.as_str() == name),
            _ => false,
        };
    });
    binds
}

/// Whether the owner binds a parameter the guard on `line` mentions in a way
/// the line scan (`name_rebound_in_owner`), which the boundary rule goes by,
/// does not see.
pub(super) fn hides_a_binding(source: &str, owner: &PythonOwner, line: usize) -> bool {
    let header = source
        .lines()
        .nth(line.saturating_sub(1))
        .unwrap_or_default();
    owner.parameters.iter().any(|parameter| {
        let name = parameter.name.as_str();
        words(header).any(|word| word == name)
            && !name_rebound_in_owner(source, owner, name)
            && binds_above(source, owner, line, name)
    })
}
