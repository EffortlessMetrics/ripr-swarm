//! A plain equality widened to an inclusive comparison differs strictly on
//! one side. Read the two returns before crediting an exact assertion there.
use super::{Comparison, if_condition, observed_arguments};
use crate::analysis::language::python as py;
use py::PythonOwner;
use py::assertion_selection::PythonAssertionFocus;
use py::boundary::{
    BoundaryActivation, CallRow, PythonBoundaryEvidence, strong_owner_call_rows_with_gaps,
    unrebound_constants,
};
use py::doctest_eval::{Value, literal};
use py::related_tests::PythonRelatedCandidate;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

pub(super) fn evidence(
    (line, new, old): (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    if old.get(..old.len() - old.trim_start().len())
        != new.get(..new.len() - new.trim_start().len())
    {
        return None;
    }
    let old = Comparison::parse(if_condition(old)?)?;
    let new = Comparison::parse(if_condition(new)?)?;
    let direction = match (old.op, new.op) {
        ("==", "<=") => "<",
        ("==", ">=") => ">",
        _ => return None,
    };
    if (old.left, old.right) != (new.left, new.right)
        || owner.owner_kind != Some(crate::domain::OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
    {
        return None;
    }

    // Only read a top-level owner whose entire body is the changed header
    // and two direct returns. This also excludes earlier paths and rebindings.
    let mut body = String::new();
    for raw in source
        .split_inclusive('\n')
        .skip(owner.start_line.checked_sub(1)?)
        .take(owner.end_line.checked_sub(owner.start_line)? + 1)
    {
        if raw.len() > 8192 - body.len() {
            return None;
        }
        body.push_str(raw);
    }
    if !body.starts_with("def ") {
        return None;
    }
    let Mod::Module(module) = py::source_facts::parse_module_result(&owner.file, &body).ok()?
    else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let (guard, otherwise) = match function.body.as_slice() {
        [Stmt::If(guard), other] if guard.orelse.is_empty() => (guard, other),
        [Stmt::If(guard)] => {
            let [other] = guard.orelse.as_slice() else {
                return None;
            };
            (guard, other)
        }
        _ => return None,
    };
    if py::source_utils::SourceText::new(&body).line_for_offset(usize::from(guard.start()))
        != line.checked_sub(owner.start_line)? + 1
    {
        return None;
    }
    let ([Stmt::Return(yes)], Stmt::Return(no)) = (guard.body.as_slice(), otherwise) else {
        return None;
    };
    let (yes, no) = (yes.value.as_deref()?, no.value.as_deref()?);
    let constants = unrebound_constants(owner, candidates);
    let (rows, gaps) = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    if rows.is_empty() {
        return None;
    }
    let discriminator = format!("{} {direction} {}", new.left, new.right);
    let mut witnessed = std::collections::BTreeSet::new();
    let mut unknown = gaps;
    let mut switched = false;
    for row in &rows {
        let (Some(before), Some(after)) = (old.holds(row), new.holds(row)) else {
            unknown = true;
            continue;
        };
        if before == after {
            continue;
        }
        switched = true;
        let distinguishes = (|| {
            let first = return_value(yes, row)?;
            let second = return_value(no, row)?;
            let (test, expected) = pinned_value(owner, candidates, focus, row)?;
            let yes_passes = equal(&first, &expected)?;
            if yes_passes == equal(&second, &expected)? {
                return Some(false);
            }
            // The test needs a passing version as well as a failing pin. A
            // preceding failure can mask the pin, and a trailing failure can
            // also make the supposedly passing version fail.
            let passing = if yes_passes == before { &old } else { &new };
            let sibling_passes = |line| {
                if test.parametrize.is_some() {
                    return false;
                }
                let mut siblings = rows
                    .iter()
                    .filter(|r| r.file == test.file && r.line == line);
                let Some(sibling) = siblings.next() else {
                    return false;
                };
                if siblings.next().is_some() {
                    return false;
                }
                (|| {
                    let (_, target) = pinned_value(owner, candidates, focus, sibling)?;
                    let branch = if passing.holds(sibling)? { yes } else { no };
                    equal(&return_value(branch, sibling)?, &target)
                })() == Some(true)
            };
            py::range_activation::closed_test_body(
                owner,
                test,
                row,
                &rows,
                |_| false,
                sibling_passes,
            )
            .then_some(true)
        })();
        match distinguishes {
            Some(true) => {
                witnessed.insert((row.file.clone(), row.line, row.text.trim().to_string()));
            }
            Some(false) => {}
            None => unknown = true,
        }
    }
    let observed_values = observed_arguments(&rows);
    let (activation, target, reason) = if !witnessed.is_empty() {
        (
            BoundaryActivation::Observed,
            Some(discriminator.clone()),
            format!(
                "A strong return assertion at `{discriminator}` passes for only one of the two branch results"
            ),
        )
    } else if unknown {
        (BoundaryActivation::UnreadInput, None, "Static analysis could not establish whether an assertion distinguishes the two branch results".into())
    } else if old.left == old.right
        || same_return(yes, no)
        || py::connective_swap::compare(new.left, direction, new.right) == Some(false)
    {
        (BoundaryActivation::Missing, None, "The strict comparison cannot select a distinguishing input for these operands and return values".into())
    } else if switched {
        (BoundaryActivation::Missing, None, "The observed inputs that switch branches give the exact return assertion the same result on both versions".into())
    } else {
        (
            BoundaryActivation::Missing,
            Some(discriminator.clone()),
            format!(
                "Every observed input gives both predicates the same truth value. Only `{discriminator}` selects a different branch"
            ),
        )
    };
    Some(PythonBoundaryEvidence {
        activation,
        discriminator: target,
        reason,
        observed_calls: witnessed,
        observed_values,
    })
}

fn pinned_value<'a>(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'a>],
    focus: &PythonAssertionFocus,
    row: &CallRow,
) -> Option<(&'a py::PythonTest, Value)> {
    candidates.iter().find_map(|candidate| {
        let test = candidate.test;
        if test.file != row.file || !candidate.relation.uses_oracle() {
            return None;
        }
        let assertion = test.assertions.iter().find(|a| {
            a.line == row.line
                && a.text.trim() == row.text.trim()
                && focus.admits(a)
                && a.oracle_strength.rank() >= crate::domain::OracleStrength::Strong.rank()
        })?;
        let Expr::Compare(cmp) = py::module_value::assertion_expression(assertion)? else {
            return None;
        };
        let ([ast::CmpOp::Eq], [right]) = (cmp.ops.as_slice(), cmp.comparators.as_slice()) else {
            return None;
        };
        let (call, target) = match (cmp.left.as_ref(), right) {
            (Expr::Call(call), target) | (target, Expr::Call(call)) => (call, target),
            _ => return None,
        };
        let names = py::module_value::keep_unshadowed(
            test,
            py::related_tests::owner_module_callees(test, owner),
        );
        if !py::oracles::plain_dotted_name(&call.func).is_some_and(|name| names.contains(&name))
            || !py::range_activation::valid_owner_call_with(
                owner,
                call,
                py::range_activation::plain_argument,
            )
        {
            return None;
        }
        Some((test, literal(target)?))
    })
}

/// Compare the pure return forms the reader understands without source
/// offsets or quote style. Interpolated bools and integers format differently
/// even when their raw Python values compare equal.
fn same_return(left: &Expr, right: &Expr) -> bool {
    fn same_scalar(left: &Expr, right: &Expr) -> bool {
        match (left, right) {
            (Expr::Name(a), Expr::Name(b)) => a.id == b.id,
            _ => literal(left)
                .zip(literal(right))
                .is_some_and(|(a, b)| a == b),
        }
    }

    match (left, right) {
        (Expr::JoinedStr(a), Expr::JoinedStr(b)) => {
            a.values.len() == b.values.len()
                && a.values.iter().zip(&b.values).all(|(x, y)| match (x, y) {
                    (Expr::FormattedValue(x), Expr::FormattedValue(y)) => {
                        x.format_spec.is_none()
                            && y.format_spec.is_none()
                            && x.conversion == ast::ConversionFlag::None
                            && y.conversion == ast::ConversionFlag::None
                            && same_scalar(&x.value, &y.value)
                    }
                    _ => same_scalar(x, y),
                })
        }
        (Expr::Name(a), Expr::Name(b)) => a.id == b.id,
        _ => {
            literal(left)
                .zip(literal(right))
                .and_then(|(a, b)| equal(&a, &b))
                == Some(true)
        }
    }
}

fn equal(left: &Value, right: &Value) -> Option<bool> {
    // Python compares bools numerically against ints; strings compare by their decoded value.
    match (left, right) {
        (Value::Str(a), Value::Str(b)) => Some(a == b),
        (Value::Str(_), _) | (_, Value::Str(_)) => Some(false),
        _ => py::boundary::literals_equal(&left.repr()?, &right.repr()?),
    }
}

fn return_value(expr: &Expr, row: &CallRow) -> Option<Value> {
    let scalar = |expr: &Expr| match expr {
        Expr::Name(name) => literal(&py::approx_band::parse_expression(
            &row.bindings.get(name.id.as_str())?.value,
        )?),
        _ => literal(expr),
    };
    let Expr::JoinedStr(joined) = expr else {
        return scalar(expr);
    };
    let mut out = String::new();
    for part in &joined.values {
        let value = match part {
            Expr::FormattedValue(f)
                if f.conversion == ast::ConversionFlag::None && f.format_spec.is_none() =>
            {
                scalar(&f.value)?
            }
            Expr::Constant(_) => literal(part)?,
            _ => return None,
        };
        match value {
            Value::Str(s) => out.push_str(&s),
            Value::Bool(_) | Value::Int(_) => out.push_str(&value.repr()?),
            _ => return None,
        }
        if out.len() > 4096 {
            return None;
        }
    }
    Some(Value::Str(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatted_returns_compare_the_actual_fields_and_their_types() -> Result<(), String> {
        for (left, right, identical) in [
            ("f'{n}{unit}'", "f\"{n}{unit}\"", true),
            ("f'prefix {n}'", "f'prefix {n}'", true),
            ("f'{n}{unit}'", "f'{unit}{n}'", false),
            ("f'{True}'", "f'{1}'", false),
            ("True", "1", true),
        ] {
            let parse = |s| py::approx_band::parse_expression(s).ok_or("invalid example");
            assert_eq!(
                same_return(&parse(left)?, &parse(right)?),
                identical,
                "{left} and {right}"
            );
        }
        Ok(())
    }
}
