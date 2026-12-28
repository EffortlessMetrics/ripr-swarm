//! An inclusive guard around existing code (#22074). At equality the
//! condition lets the old body run. Keep the equality witness and require
//! an observed call on the side where that body is now skipped too.

use super::super::discarded_call::{ReturnShape, weak_read::only_prints};
use super::super::{PythonAssertionFocus, StrongOwnerCallRows, strong_owner_call_rows_detail};
use super::{
    Arm, BoundaryActivation, CallRow, Calls, ChangedFile, Entering, Expr, Mod,
    PythonModuleConstant, PythonOwner, PythonRelatedCandidate, PythonTest, SourceText, Stmt,
    Strict, ValueContext, ValueFact, Verdict, ast, compare, end_of, nearest, parameters,
    parse_module_shared, resolve_gate_operand, span, start_of, static_operand,
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::admission::mentions_word;
use crate::analysis::language::python::oracles::compared_operands;
use crate::analysis::language::python::truthiness_swap::strip_trailing_comment;
use std::collections::BTreeSet;

/// An added header alone says nothing about the old behavior. Require the
/// code removed at this very edit to be the arm's body, indented one level
/// deeper, or an `else:` that became an `elif` over the retained body.
pub(super) fn old_body(
    arm: &ast::StmtIf,
    source: &SourceText<'_>,
    changed: &ChangedFile,
    added: &BTreeSet<usize>,
    line: usize,
) -> bool {
    let Expr::Compare(test) = arm.test.as_ref() else {
        return false;
    };
    // Only direct comparisons belong here. In particular, len(...) has
    // its own evidence rule.
    let plain = |expr: &Expr| matches!(expr, Expr::Name(_) | Expr::Constant(_) | Expr::UnaryOp(_));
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
    let first_line = source.line_for_offset(start_of(first));
    if first_line <= line {
        return false;
    }
    let mut start = line;
    while start > 1 && added.contains(&(start - 1)) {
        start -= 1;
    }
    let mut removed = changed
        .removed_lines
        .iter()
        .filter(|old| old.new_side_line == start)
        .map(|old| strip_trailing_comment(&old.text).trim_end())
        .filter(|old| !old.is_empty());
    let Some(old) = removed.next() else {
        return false;
    };
    let indent = source[..start_of(arm)]
        .rsplit('\n')
        .next()
        .unwrap_or_default();
    if old.strip_prefix(indent) != Some(old.trim_start()) {
        return false;
    }
    if old.trim_start() == "else:" {
        return source[start_of(arm)..].starts_with("elif")
            && !added.contains(&first_line)
            && removed.next().is_none();
    }
    let body = &source[start_of(first)..end_of(last)];
    std::iter::once(old)
        .chain(removed)
        .map(str::trim_start)
        .eq(body
            .lines()
            .map(|line| strip_trailing_comment(line).trim())
            .filter(|line| !line.is_empty()))
}

/// A strong assertion can share a line with other calls. Filter their byte
/// ranges locally, before the ordinary reader groups owner calls by line.
/// The test facts used by other predicates remain unchanged.
fn test_inputs(
    owner: &PythonOwner,
    test: &PythonTest,
    returns: ReturnShape,
) -> Option<Box<PythonTest>> {
    let body = &test.body_text;
    if !body.contains([',', ';']) {
        return None;
    }
    let module = parse_module_shared(&test.file, body).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let inline = |stmt: &Stmt| {
        body[..start_of(stmt)]
            .trim_end_matches([' ', '\t'])
            .ends_with(';')
            || body[end_of(stmt)..]
                .trim_start_matches([' ', '\t'])
                .starts_with(';')
    };
    let direct = |call: &ast::ExprCall| matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == owner.name);
    let mut filtered = None;
    let mut ignore = |expr: &Expr| {
        let input = filtered.get_or_insert_with(|| Box::new(test.clone()));
        input.dead_ranges.push((start_of(expr), end_of(expr)));
    };
    visit_statements(&module.body, &mut |stmt| match stmt {
        Stmt::Assert(check) => {
            if let Some(msg) = &check.msg {
                ignore(msg);
            }
        }
        Stmt::Expr(expression) => {
            let Expr::Call(call) = expression.value.as_ref() else {
                return;
            };
            if let Some((first, second)) = compared_operands(call) {
                // unittest evaluates the message but does not compare it.
                for arg in call
                    .args
                    .iter()
                    .chain(call.keywords.iter().map(|kw| &kw.value))
                {
                    if !std::ptr::eq(arg, first) && !std::ptr::eq(arg, second) {
                        ignore(arg);
                    }
                }
            } else if inline(stmt) && (direct(call) || only_prints(call, test, returns)) {
                ignore(&expression.value);
            }
        }
        Stmt::Assign(assign) if inline(stmt) => {
            let unused = |target: &Expr| match target {
                Expr::Name(name) => !mentions_word(&body[end_of(stmt)..], name.id.as_str()),
                _ => false,
            };
            if matches!(assign.value.as_ref(), Expr::Call(call) if direct(call))
                && assign.targets.iter().all(unused)
            {
                ignore(&assign.value);
            }
        }
        _ => {}
    });
    // Comparing a single element of a literal pair reads only that element.
    // Keep a comparison of the whole pair intact.
    if body.contains('[') {
        visit_exprs_in_statements(&module.body, &mut |expr| {
            let Expr::Subscript(sub) = expr else { return };
            let items = match sub.value.as_ref() {
                Expr::Tuple(tuple) => &tuple.elts,
                Expr::List(list) => &list.elts,
                _ => return,
            };
            if items.iter().any(|item| matches!(item, Expr::Starred(_))) {
                return;
            }
            let Ok(index) = body[span(sub.slice.as_ref())].parse::<isize>() else {
                return;
            };
            let selected = usize::try_from(index)
                .ok()
                .or_else(|| items.len().checked_add_signed(index));
            if let Some(selected) = selected.and_then(|index| items.get(index)) {
                for item in items {
                    if !std::ptr::eq(item, selected) {
                        ignore(item);
                    }
                }
            }
        });
    }
    filtered
}

pub(in crate::analysis::language::python::boundary) fn call_rows(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    returns: ReturnShape,
) -> StrongOwnerCallRows {
    let tests: Vec<_> = related
        .iter()
        .map(|c| test_inputs(owner, c.test, returns))
        .collect();
    let candidates: Vec<_> = related
        .iter()
        .zip(&tests)
        .map(|(c, input)| PythonRelatedCandidate {
            test: input.as_deref().unwrap_or(c.test),
            ..*c
        })
        .collect();
    strong_owner_call_rows_detail(owner, constants, &candidates, focus, false)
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
        let operator = if self.outside.up { ">" } else { "<" };
        for row in calls.rows {
            let Some(value) = resolve_gate_operand(variable, row, calls.constants) else {
                unread = true;
                continue;
            };
            match (
                arm.reached(owner, row, calls),
                compare(&value, "==", &self.bound),
                compare(&value, operator, &self.bound),
            ) {
                (Some(false), _, _) | (_, Some(false), Some(false)) => continue,
                (Some(true), Some(bound), Some(outside)) => {
                    if !arm.shows(&shown, row, calls.related)
                        || (outside && arm.tells(owner, row) == Some(false))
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
        // Vary a call known to reach the header first. An earlier row
        // can be turned away solely because of another argument.
        let like = witnesses
            .first()
            .map(|(row, _)| *row)
            .or_else(|| calls.rows.first().copied());
        let complete = at_bound && skipped;
        if complete {
            for (row, value) in witnesses {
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
            let ask = like
                .filter(|_| !unread && (shown.result || !shown.attributes.is_empty()))
                .and_then(|like| self.ask(arm, owner, calls, like, at_bound, skipped));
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
            reason,
        }
    }
}
