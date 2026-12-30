//! An inclusive guard around existing code (#22074). At equality the
//! condition lets the old body run. Keep the equality witness and require
//! an observed call on the side where that body is now skipped too.

use super::super::discarded_call::strong_assertion_reads;
use super::{
    Arm, BoundaryActivation, CallRow, Calls, ChangedFile, Entering, Expr, Mod,
    PythonModuleConstant, PythonOwner, PythonRelatedCandidate, SourceText, Stmt, Strict,
    ValueContext, ValueFact, Verdict, ast, compare, end_of, guard_condition_holds, nearest,
    parameters, parse_module_shared, resolve_gate_operand, span, start_of, static_operand,
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::admission::mentions_word;
use crate::analysis::language::python::truthiness_swap::strip_trailing_comment;
use crate::domain::OracleStrength;
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet};

/// Statement boundaries in the base file. A replacement run can include
/// another edit just above the code that moved into the new arm.
#[derive(Default)]
pub(super) struct Previous<'a> {
    ends: BTreeMap<usize, usize>,
    alternatives: BTreeMap<usize, &'a str>,
}

impl<'a> Previous<'a> {
    pub(super) fn read(old: &'a str, changed: &ChangedFile) -> Option<Self> {
        let module = parse_module_shared(&changed.path, old).ok()?;
        let Mod::Module(module) = module.as_ref() else {
            return None;
        };
        let text = SourceText::new(old);
        let mut prior = Self::default();
        visit_statements(&module.body, &mut |stmt| {
            let first = text.line_for_offset(start_of(stmt));
            prior.ends.insert(first, text.line_for_offset(end_of(stmt)));
            let Stmt::If(found) = stmt else { return };
            let (Some(last), Some(start), Some(end)) =
                (found.body.last(), found.orelse.first(), found.orelse.last())
            else {
                return;
            };
            let gap = end_of(last)..start_of(start);
            if let Some(offset) = old[gap.clone()]
                .lines()
                .position(|s| strip_trailing_comment(s).trim() == "else:")
            {
                prior.alternatives.insert(
                    text.line_for_offset(gap.start) + offset,
                    &old[start_of(start)..end_of(end)],
                );
            }
        });
        Some(prior)
    }
}

/// An added header alone says nothing about the old behavior. Require the
/// code removed at this very edit to be the arm's body, indented one level
/// deeper, or an `else:` that became an `elif` over the retained body.
pub(super) fn old_body<'a>(
    arm: &ast::StmtIf,
    source: &SourceText<'_>,
    changed: &ChangedFile,
    added: &BTreeSet<usize>,
    line: usize,
    previous: impl FnOnce() -> Option<&'a Previous<'a>>,
) -> bool {
    let Expr::Compare(test) = arm.test.as_ref() else {
        return false;
    };
    // Only direct comparisons belong here. In particular, len(...) has
    // its own evidence rule.
    let plain = |expr: &Expr| {
        matches!(expr, Expr::Name(_))
            || (matches!(expr, Expr::Constant(_) | Expr::UnaryOp(_))
                && static_operand(&source[span(expr)], &[])
                    .is_some_and(|value| value.parse::<f64>().is_ok()))
    };
    if !matches!(test.ops.as_slice(), [ast::CmpOp::LtE | ast::CmpOp::GtE])
        || !plain(&test.left)
        || !test.comparators.first().is_some_and(plain)
        || source.line_for_offset(start_of(arm)) != line
    {
        return false;
    }
    let (Some(first), Some(last)) = (arm.body.first(), arm.body.last()) else {
        return false;
    };
    let Some(prior) = previous() else {
        return false;
    };
    let mut start = line;
    while start > 1 && added.contains(&(start - 1)) {
        start -= 1;
    }
    let removed: Vec<_> = changed
        .removed_lines
        .iter()
        .filter(|old| old.new_side_line == start)
        .map(|old| (old.line, strip_trailing_comment(&old.text).trim_end()))
        .filter(|(_, old)| !old.is_empty())
        .collect();
    let indent = source[..start_of(arm)]
        .rsplit('\n')
        .next()
        .unwrap_or_default();
    let aligned = |old: &str| old.strip_prefix(indent) == Some(old.trim_start());
    if let Some(&(at, old)) = removed.last()
        && old.trim_start() == "else:"
    {
        // The first retained line alone cannot rule out an edit later in
        // the old else suite, possibly in a different replacement run.
        return source[start_of(arm)..].starts_with("elif")
            && aligned(old)
            && prior.alternatives.get(&at).copied()
                == Some(&source[start_of(first)..end_of(last)]);
    }
    // A replacement before or after the arm can share this run. Require
    // room for those other lines on their own side of the new arm, and
    // exactly one matching sequence of whole statements in this block.
    let end = source.line_for_offset(end_of(arm));
    let following = (end + 1..).take_while(|at| added.contains(at)).count();
    if removed.is_empty() || removed.iter().any(|(_, old)| !old.starts_with(indent)) {
        return false;
    }
    let matches = |offset: &usize| {
        let mut lines = removed[*offset..].iter();
        for stmt in &arm.body {
            let Some(&(at, first)) = lines.as_slice().first() else {
                return false;
            };
            if !aligned(first) {
                return false;
            }
            let mut last = None;
            for code in source[span(stmt)]
                .lines()
                .map(|s| strip_trailing_comment(s).trim())
                .filter(|s| !s.is_empty())
            {
                let Some((old_line, old)) = lines.next() else {
                    return false;
                };
                if old.trim_start() != code {
                    return false;
                }
                last = Some(old_line);
            }
            if last.is_none() || last != prior.ends.get(&at) {
                return false;
            }
        }
        lines.len() <= following
    };
    (0..removed.len().min(line - start + 1))
        .filter(matches)
        .take(2)
        .count()
        == 1
}

/// The skipped path either returns directly or supplies the other value
/// of a local read by the return after the chain. Only use the assignment
/// immediately before the guard or the single one in the selected suite.
pub(super) fn alternative<'a>(
    arm: &Arm<'a>,
    owner: &PythonOwner,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<(&'a Stmt, Option<&'a ast::StmtAssign>)> {
    let mut branch = arm.found.orelse.as_slice();
    while let [Stmt::If(next)] = branch {
        let test = next.test.as_ref();
        let at = arm.source[..start_of(test)].matches('\n').count();
        let holds = guard_condition_holds(owner, arm.text(test), at, row, constants, arm.source)?;
        branch = if holds { &next.body } else { &next.orelse };
    }
    match branch {
        [ret @ Stmt::Return(_), ..] => return Some((ret, None)),
        [Stmt::Assign(assign)] => return Some((arm.next?, Some(assign))),
        [] => {}
        _ => return None,
    }
    let initial = match (arm.found.body.as_slice(), arm.previous) {
        ([Stmt::Assign(body)], Some(Stmt::Assign(assign)))
            if matches!(
                (body.targets.as_slice(), assign.targets.as_slice()),
                ([Expr::Name(left)], [Expr::Name(right)]) if left.id == right.id
            ) =>
        {
            Some(assign)
        }
        _ => None,
    };
    Some((arm.next?, initial))
}

/// A line can include both a strong assertion and an unrelated call. Use
/// the call's position and the operands retained by the oracle, which omit
/// both pytest and unittest diagnostics. For a call bound to a local, use
/// the ordinary test-side check for a strong read of that particular call.
fn observed(row: &CallRow, owner: &PythonOwner, related: &[PythonRelatedCandidate<'_>]) -> bool {
    let Some(at) = row.call_start else {
        return true;
    };
    let Some(test) = related.iter().map(|candidate| candidate.test).find(|test| {
        test.file == row.file
            && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
    }) else {
        return false;
    };
    let contains =
        |range: TextRange| (usize::from(range.start())..usize::from(range.end())).contains(&at);
    let assertion = test
        .assertions
        .iter()
        .find(|a| a.source_range.is_some_and(contains));
    if let Some(assertion) = assertion {
        if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
            || (!assertion.observed_operands.is_empty()
                && !assertion
                    .observed_operands
                    .iter()
                    .any(|(_, range)| contains(*range)))
        {
            return false;
        }
        if !assertion.text.contains('[') {
            return true;
        }
    }
    let body = &test.body_text;
    let Ok(module) = parse_module_shared(&test.file, body) else {
        return false;
    };
    let Mod::Module(module) = module.as_ref() else {
        return false;
    };
    if assertion.is_none() {
        // A bare call inside a block can be the only owner call in a
        // test with an unrelated strong assertion. Require a real binding
        // before looking for an assertion on a different statement.
        let mut bound = false;
        visit_statements(&module.body, &mut |stmt| {
            let target = match stmt {
                Stmt::Assign(a) if span(a.value.as_ref()).contains(&at) => a.targets.first(),
                Stmt::AnnAssign(a) if a.value.as_deref().is_some_and(|v| span(v).contains(&at)) => {
                    Some(a.target.as_ref())
                }
                _ => None,
            };
            if let Some(Expr::Name(name)) = target {
                bound |= test.assertions.iter().any(|a| {
                    a.oracle_strength.rank() >= OracleStrength::Strong.rank()
                        && mentions_word(&a.gate_text, name.id.as_str())
                });
            }
        });
        if !bound || !strong_assertion_reads(row, owner, related) {
            return false;
        }
    }
    // Comparing (f(5), f(6))[0] reads only the first element. Comparing
    // the whole tuple or list can still observe both.
    let mut read = true;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let Expr::Subscript(sub) = expr else { return };
        if !span(sub.value.as_ref()).contains(&at) {
            return;
        }
        let items = match sub.value.as_ref() {
            Expr::Tuple(tuple) => &tuple.elts,
            Expr::List(list) => &list.elts,
            _ => return,
        };
        let index = body[span(sub.slice.as_ref())]
            .parse::<isize>()
            .ok()
            .and_then(|i| {
                usize::try_from(i)
                    .ok()
                    .or_else(|| items.len().checked_add_signed(i))
            });
        read &= !items.iter().any(|item| matches!(item, Expr::Starred(_)))
            && index
                .and_then(|i| items.get(i))
                .is_some_and(|item| span(item).contains(&at));
    });
    read
}

/// Negating the one inclusive comparison gives the strict side. Reuse the
/// inserted-arm search for the nearest input that reaches the condition and
/// can give a different result, including comparisons with the bound first.
pub(super) struct Wrapper<'a> {
    pub(super) skip: Strict<'a>,
    outside: Entering<'a>,
    bound: String,
}

impl<'a> Wrapper<'a> {
    pub(super) fn read(arm: &Arm<'a>, constants: &[PythonModuleConstant]) -> Option<Self> {
        let Expr::Compare(test) = arm.found.test.as_ref() else {
            return None;
        };
        let skip = Strict {
            left: arm.text(&test.left),
            operator: match test.ops.as_slice() {
                [ast::CmpOp::LtE] => ">",
                [ast::CmpOp::GtE] => "<",
                _ => return None,
            },
            right: arm.text(test.comparators.first()?),
        };
        let outside = skip.entering(constants)?;
        if !parameters(arm.function).any(|name| name == outside.variable) {
            return None;
        }
        let bound = static_operand(skip.left, constants)
            .or_else(|| static_operand(skip.right, constants))?;
        Some(Self {
            skip,
            outside,
            bound,
        })
    }

    pub(super) fn ask(
        &self,
        arm: &Arm<'_>,
        owner: &PythonOwner,
        calls: &Calls<'_>,
        like: &CallRow,
        at_bound: bool,
        skipped: bool,
    ) -> Option<String> {
        let name = self.outside.variable;
        let mut needed = Vec::new();
        if !at_bound {
            let mut tried = like.clone();
            tried.bindings.get_mut(name)?.value.clone_from(&self.bound);
            if arm.reached(owner, &tried, calls) != Some(true) {
                return None;
            }
            needed.push(self.bound.clone());
        }
        if !skipped {
            let next = nearest(arm, &self.skip, &self.outside, owner, like, calls).value?;
            needed.push(next.to_string());
        }
        let each = if needed.len() > 1 {
            ", one assertion each"
        } else {
            ""
        };
        Some(format!("{name} == {}{each}", needed.join(" and ")))
    }

    pub(super) fn evidence(
        &self,
        arm: &Arm<'_>,
        owner: &PythonOwner,
        calls: &Calls<'_>,
        mut observed_values: Vec<ValueFact>,
        record_observed: &mut dyn FnMut(&CallRow),
    ) -> Verdict {
        let variable = self.outside.variable;
        let condition = arm.text(&arm.found.test);
        let shown = arm.shown();
        let mut unread = calls.gaps;
        let mut at_bound = false;
        let mut skipped = false;
        let mut witnesses = Vec::new();
        let mut reachable = Vec::new();
        let operator = if self.outside.up { ">" } else { "<" };
        for row in calls.rows {
            if !observed(row, owner, calls.related) {
                continue;
            }
            let Some(value) = resolve_gate_operand(variable, row, calls.constants) else {
                unread = true;
                continue;
            };
            let reach = arm.reached(owner, row, calls);
            if reach == Some(true) {
                reachable.push(*row);
            }
            match (
                reach,
                compare(&value, "==", &self.bound),
                compare(&value, operator, &self.bound),
            ) {
                (Some(false), _, _) | (_, Some(false), Some(false)) => continue,
                (Some(true), Some(bound), Some(outside)) => {
                    if !arm.shows(&shown, row, calls.related)
                        || (outside && arm.tells(owner, row, None) == Some(false))
                    {
                        continue;
                    }
                    at_bound |= bound;
                    skipped |= outside;
                    witnesses.push((*row, value));
                }
                _ => unread = true,
            }
        }
        let complete = at_bound && skipped;
        if complete {
            for (row, value) in &witnesses {
                record_observed(row);
                observed_values.push(ValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{variable} == {value}"),
                    context: ValueContext::FunctionArgument,
                });
            }
        }
        crate::analysis::classify::sort_value_facts(&mut observed_values);
        let (activation, discriminator, reason) = if complete {
            (
                BoundaryActivation::Observed,
                Some(format!("{variable} == {}", self.bound)),
                format!(
                    "Strong related test calls reach `{condition}` both at the bound and where it skips the old body"
                ),
            )
        } else {
            // A different argument can block the first row. Prefer a
            // witness, then vary the other calls known to reach the header.
            let ask = if !unread && (shown.result || !shown.attributes.is_empty()) {
                witnesses
                    .iter()
                    .map(|(row, _)| *row)
                    .chain(reachable)
                    .chain(calls.rows.first().copied())
                    .find_map(|like| self.ask(arm, owner, calls, like, at_bound, skipped))
            } else {
                None
            };
            (
                BoundaryActivation::Missing,
                ask,
                format!(
                    "The added condition `{condition}` runs the old body at equality. A test must check the result at the bound and where the condition skips that body"
                ),
            )
        };
        Verdict {
            activation,
            discriminator,
            observed_values,
            // An exception from the retained body cannot identify a
            // call on the new path that skips it.
            pinned_raises: BTreeSet::new(),
            reason,
        }
    }
}
