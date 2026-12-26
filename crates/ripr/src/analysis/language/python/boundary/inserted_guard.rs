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
//! added with no old counterpart in a function that was there before, no old
//! code was replaced by them, and a following `elif` is all old or all new
//! (`inserted_guard_lines`). A guard wrapped around old code, or one that
//! spells out an old conditional expression, is not such an arm. The input at
//! its boundary may skip code that used to run.
//!
//! An inclusive comparison (`<=`, `>=`) keeps the equality rule: its boundary
//! value enters the arm.
//!
//! A call is a witness when all of this is read:
//! - the whole condition holds for its arguments;
//! - every condition decided before the header lets the call get there. A
//!   check that only raises is passed by a call whose result a test reads;
//! - the body can show in what the test reads: it returns, raises, changes
//!   something the function goes on to use, or stores an attribute the test
//!   asserts on. A body that only logs leaves the result alone;
//! - the new code does not return the value the old code returned, where both
//!   can be computed (`if n < 1: return 0` above `return n * 2` for `n == 0`).
//!   Two results that are not both computed are taken to differ.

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
        ["if ", "if(", "elif ", "elif("]
            .iter()
            .any(|word| text.starts_with(word))
            && text.contains(['<', '>'])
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
                text.line_for_offset(usize::from(first.range().start())),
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
        let start = text.line_for_offset(usize::from(arm.test.range().start()));
        let test_end = text.line_for_offset(usize::from(arm.test.range().end()));
        let end = text.line_for_offset(usize::from(closing.range().end()));
        let chain_end = text.line_for_offset(usize::from(arm.range().end()));
        if start != test_end
            || !new(start)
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
            found.insert(start);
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

fn find_arm<'a>(
    body: &'a [Stmt],
    line: usize,
    text: &SourceText<'_>,
) -> Option<(&'a ast::StmtIf, Option<&'a Stmt>)> {
    for (index, stmt) in body.iter().enumerate() {
        let inner = match stmt {
            Stmt::If(found) => {
                if text.line_for_offset(usize::from(found.test.range().start())) == line {
                    let next = body.get(index + 1).filter(|_| found.orelse.is_empty());
                    return Some((found, next));
                }
                find_arm(&found.body, line, text).or_else(|| find_arm(&found.orelse, line, text))
            }
            Stmt::With(with) => find_arm(&with.body, line, text),
            Stmt::Try(tried) => find_arm(&tried.body, line, text),
            _ => None,
        };
        if inner.is_some() {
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
        let range = usize::from(stmt.range().start())..usize::from(stmt.range().end());
        let encloses = range.contains(&start);
        match stmt {
            Stmt::If(found) if usize::from(found.test.range().start()) == start => return Some(()),
            Stmt::If(found) if encloses => {
                let within = found.body.iter().any(|stmt| {
                    (usize::from(stmt.range().start())..usize::from(stmt.range().end()))
                        .contains(&start)
                });
                path.push(Step {
                    test: &found.test,
                    needed: within,
                    raises: !within && only_raises(&found.body),
                });
                let inner = if within { &found.body } else { &found.orelse };
                return steps_to(inner, start, path);
            }
            Stmt::With(with) if encloses => return steps_to(&with.body, start, path),
            Stmt::Try(tried) if encloses => return steps_to(&tried.body, start, path),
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
    fn of(module: &'a [Stmt], source: &'a str, owner: &PythonOwner, line: usize) -> Option<Self> {
        let function = owner_function(module, source, owner)?;
        let text = SourceText::new(source);
        let (found, next) = find_arm(&function.body, line, &text)?;
        let mut path = Vec::new();
        let start = usize::from(found.test.range().start());
        let reached = steps_to(&function.body, start, &mut path).is_some();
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
        let raising = expects_an_exception(row, calls.related);
        if raising && self.may_raise_first() && !self.raise_is_pinned(row, calls.related) {
            return None;
        }
        let mut read = Some(true);
        for step in self.path.as_ref()? {
            let test = step.test;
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
    /// code before the header spells it.
    fn raise_is_pinned(&self, row: &CallRow, related: &[PythonRelatedCandidate<'_>]) -> bool {
        let within = |start: usize, end: usize| self.source.get(start..end).unwrap_or_default();
        let header = usize::from(self.found.test.range().start());
        let before = within(usize::from(self.function.range().start()), header);
        let body = self.found.body.first().zip(self.found.body.last());
        let body = body.map_or("", |(first, last)| {
            within(
                usize::from(first.range().start()),
                usize::from(last.range().end()),
            )
        });
        calling_tests(row, related).any(|test| {
            test.body_text
                .lines()
                .take((row.line + 1).saturating_sub(test.line))
                .filter_map(|line| line.split_once("match=")?.1.trim_start_matches('r').get(..))
                .last()
                .and_then(|rest| {
                    let quote = rest.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
                    rest[1..].split_once(quote)
                })
                .is_some_and(|(message, _)| {
                    !message.is_empty() && body.contains(message) && !before.contains(message)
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
                .take_while(|stmt| usize::from(stmt.range().start()) < start)
                .any(|stmt| match stmt {
                    Stmt::Expr(expr) => !matches!(expr.value.as_ref(), Expr::Constant(_)),
                    Stmt::Assign(assign) => !plain(&assign.value),
                    // Its condition is a step of the path.
                    Stmt::If(found) => {
                        usize::from(found.range().end()) > start
                            && usize::from(found.test.range().start()) != start
                            && (steps(&found.body, start) || steps(&found.orelse, start))
                    }
                    Stmt::Pass(_) | Stmt::Assert(_) => false,
                    _ => true,
                })
        }
        steps(
            &self.function.body,
            usize::from(self.found.test.range().start()),
        )
    }

    /// What the caller can see of a run of the body: it leaves with a result
    /// or an exception, or changes something the function uses after it.
    fn shown(&self) -> Shown {
        let end = usize::from(self.found.range().end());
        let mut own = body_bound_names(&self.function.body).unwrap_or_default();
        own.extend(parameters(self.function).map(str::to_string));
        let mut later = BTreeSet::new();
        let mut replaced = BTreeSet::new();
        for stmt in &self.function.body {
            // `print(n)` and `log.info(n)` hand the value to nothing the
            // function returns. `out.append(n)` does.
            let mut aside = Vec::new();
            visit_statements(std::slice::from_ref(stmt), &mut |stmt| {
                if let Stmt::Expr(expr) = stmt
                    && let Expr::Call(call) = expr.value.as_ref()
                    && !changed_by_method(call)
                        .is_some_and(|name| own.iter().any(|own| own == name))
                {
                    aside.push(usize::from(expr.range().start())..usize::from(expr.range().end()));
                }
            });
            visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| {
                let at = usize::from(expr.range().start());
                if at < end || aside.iter().any(|call| call.contains(&at)) {
                    return;
                }
                match expr {
                    Expr::Name(name)
                        if matches!(name.ctx, ExprContext::Load)
                            && !replaced.contains(name.id.as_str()) =>
                    {
                        later.insert(name.id.to_string());
                    }
                    Expr::Attribute(read) if matches!(read.ctx, ExprContext::Load) => {
                        later.insert(self.text(expr).to_string());
                    }
                    _ => {}
                }
            });
            // Bound again before it is read: the arm's value is gone.
            if let Stmt::Assign(assign) = stmt
                && usize::from(assign.range().start()) >= end
            {
                for target in &assign.targets {
                    if let Expr::Name(name) = target {
                        replaced.insert(name.id.to_string());
                    }
                }
            }
        }
        let mut shown = Shown::default();
        shown.read(
            &self.found.body,
            &Later {
                read: &later,
                own: &own,
                arm: self,
            },
        );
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
        let old = computed(next, &bindings)?;
        let new = match body {
            Stmt::Return(new) => computed(new.value.as_deref()?, &bindings)?,
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return None;
                };
                let value = computed(&assign.value, &bindings)?;
                bindings.retain(|(name, _)| name != target.id.as_str());
                bindings.push((target.id.to_string(), value));
                computed(next, &bindings)?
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

/// The code after the arm, as far as it can carry what the body changes.
struct Later<'a> {
    /// Names and attributes it reads.
    read: &'a BTreeSet<String>,
    /// The function's own names.
    own: &'a [String],
    arm: &'a Arm<'a>,
}

/// The plain name on whose value, or on a part of whose value, an expression
/// statement calls a method (`items` in `items.append(v)`).
fn changed_by_method(call: &ast::ExprCall) -> Option<&str> {
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    let mut holder = method.value.as_ref();
    loop {
        holder = match holder {
            Expr::Subscript(item) => item.value.as_ref(),
            Expr::Attribute(part) => part.value.as_ref(),
            Expr::Name(name) if !matches!(name.id.as_str(), "self" | "cls") => {
                return Some(name.id.as_str());
            }
            _ => return None,
        };
    }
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
    fn read(&mut self, body: &[Stmt], later: &Later<'_>) {
        for stmt in body {
            match stmt {
                Stmt::Return(_) | Stmt::Raise(_) | Stmt::Assert(_) => self.result = true,
                Stmt::Assign(assign) => {
                    for target in &assign.targets {
                        self.store(target, later);
                    }
                }
                Stmt::AugAssign(assign) => self.store(&assign.target, later),
                Stmt::AnnAssign(assign) if assign.value.is_some() => {
                    self.store(&assign.target, later);
                }
                Stmt::Delete(delete) => {
                    for target in &delete.targets {
                        self.store(target, later);
                    }
                }
                Stmt::With(with) => self.read(&with.body, later),
                Stmt::Try(tried) => self.read(&tried.body, later),
                // Whichever way the inner condition goes.
                Stmt::If(inner) => {
                    let mut arms = [Self::default(), Self::default()];
                    arms[0].read(&inner.body, later);
                    arms[1].read(&inner.orelse, later);
                    self.result |= arms.iter().all(|arm| arm.result);
                }
                Stmt::Expr(expr) => match expr.value.as_ref() {
                    Expr::Yield(_) | Expr::YieldFrom(_) => self.result = true,
                    // `items.append(v)` on a value the function goes on to use.
                    Expr::Call(call) => {
                        self.result |= changed_by_method(call).is_some_and(|name| {
                            later.read.contains(name) && later.own.iter().any(|own| own == name)
                        });
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn store(&mut self, target: &Expr, later: &Later<'_>) {
        match target {
            Expr::Name(name) => self.result |= later.read.contains(name.id.as_str()),
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for target in elts {
                    self.store(target, later);
                }
            }
            Expr::Attribute(attribute) => {
                self.result |= later.read.contains(later.arm.text(target));
                self.attributes.push(attribute.attr.to_string());
            }
            // `d["n"] = 0` shows where `d` is read afterwards.
            Expr::Subscript(item) => {
                if let Expr::Name(name) = item.value.as_ref() {
                    self.result |= later.read.contains(name.id.as_str());
                }
            }
            _ => {}
        }
    }

    /// Whether the test that makes the call can see the body run: the result
    /// shows it, or the test asserts on a stored attribute from the call on.
    fn to(&self, row: &CallRow, related: &[PythonRelatedCandidate<'_>]) -> bool {
        self.result
            || calling_tests(row, related).any(|test| {
                test.body_text
                    .lines()
                    .skip(row.line.saturating_sub(test.line))
                    .filter(|line| {
                        line.trim_start().starts_with("assert") || line.contains(".assert")
                    })
                    .any(|line| {
                        self.attributes.iter().any(|attribute| {
                            line.split('.').skip(1).any(|rest| {
                                rest.strip_prefix(attribute.as_str()).is_some_and(|rest| {
                                    !rest.starts_with(is_python_identifier_char)
                                })
                            })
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
        let at = arm.source[..usize::from(test.range().start())]
            .matches('\n')
            .count();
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
            found.value = Some(value);
            found.holds = matches!(arm.found.test.as_ref(), Expr::Compare(_));
            break;
        };
        binding.value = value.to_string();
        let held = holds(arm, strict, owner, &tried, calls.constants);
        if held == Some(false) || arm.reached(owner, &tried, calls) == Some(false) {
            continue;
        }
        if arm.tells(owner, &tried) == Some(false) {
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
    let found = nearest(&arm, &strict, &entering, owner, &like, &calls);
    Some(found.value.map_or(condition, |value| {
        format!("{} == {value}", entering.variable)
    }))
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

    let mut observed = false;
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
