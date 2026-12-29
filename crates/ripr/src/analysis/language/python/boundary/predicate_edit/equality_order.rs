//! Read both returns before crediting an assertion on a call that switches
//! branches. Widening equality changes one strict side. Adding a flag beside
//! a length test changes only calls where the comparison lets the flag decide.
use super::super::length_boundary::AddedFlag;
use super::{Comparison, if_condition, observed_arguments};
use crate::analysis::language::python as py;
use py::PythonOwner;
use py::assertion_selection::PythonAssertionFocus;
use py::boundary::{
    BoundaryActivation, CallRow, ObservedCalls, PythonBoundaryEvidence,
    strong_owner_call_rows_with_gaps, unrebound_constants,
};
use py::doctest_eval::{Value, literal};
use py::related_tests::PythonRelatedCandidate;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

enum Edit<'a> {
    Widened {
        old: Comparison<'a>,
        new: Comparison<'a>,
        direction: &'static str,
    },
    Added(AddedFlag),
}

impl<'a> Edit<'a> {
    fn read(old: &'a str, new: &'a str, owner: &PythonOwner, source: &str) -> Option<Self> {
        if let Some(flag) = AddedFlag::read(old, new, owner, source) {
            return Some(Self::Added(flag));
        }
        let old = Comparison::parse(old)?;
        let new = Comparison::parse(new)?;
        let direction = match (old.op, new.op) {
            ("==", "<=") => "<",
            ("==", ">=") => ">",
            _ => return None,
        };
        ((old.left, old.right) == (new.left, new.right)).then_some(Self::Widened {
            old,
            new,
            direction,
        })
    }

    fn branches(&self, row: &CallRow) -> (Option<bool>, Option<bool>) {
        match self {
            Self::Widened { old, new, .. } => (old.holds(row), new.holds(row)),
            Self::Added(flag) => flag
                .branches(row)
                .map_or((None, None), |(before, after)| (Some(before), Some(after))),
        }
    }
}

pub(super) fn evidence(
    (line, new, old): (usize, &str, &str),
    (owner, owners): (&PythonOwner, &[PythonOwner]),
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    if old.get(..old.len() - old.trim_start().len())
        != new.get(..new.len() - new.trim_start().len())
    {
        return None;
    }
    if owner.owner_kind != Some(crate::domain::OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
    {
        return None;
    }

    let edit = Edit::read(if_condition(old)?, if_condition(new)?, owner, source)?;
    if matches!(edit, Edit::Added(_)) {
        // A module can discover a function without spelling its name, then
        // replace its code or defaults before the asserted call runs.
        let module = owners
            .iter()
            .find(|other| other.is_module_owner() && other.file == owner.file)?;
        let foreign = &module.foreign_writes;
        // Keyword-only defaults live in a mutable dict. Reflective code
        // can update that dict without assigning the attribute itself.
        let keyword_defaults = owner
            .parameters
            .iter()
            .any(|parameter| parameter.keyword_only && parameter.default.is_some());
        if foreign.may_replace_reader_code()
            || foreign.may_rebind(&owner.name, &owner.file)
            || (keyword_defaults
                && (foreign.reflection_elsewhere()
                    || py::module_value::mentions_reflection(source)))
        {
            return None;
        }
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
    let pin = |row: &CallRow| pinned_value(owner, candidates, focus, row, &edit);
    let defaults = matches!(edit, Edit::Added(_)).then_some(function.args.as_ref());
    let returned = |expr, row| return_value(expr, row, defaults);
    let mut witnessed = ObservedCalls::default();
    let mut flag_inputs = Vec::new();
    let mut unknown = gaps;
    let mut switched = false;
    for row in &rows {
        let (Some(before), Some(after)) = edit.branches(row) else {
            unknown = true;
            continue;
        };
        if before == after {
            continue;
        }
        switched = true;
        let distinguishes = (|| {
            let first = returned(yes, row)?;
            let second = returned(no, row)?;
            let (test, expected) = pin(row)?;
            let yes_passes = equal(&first, &expected)?;
            if yes_passes == equal(&second, &expected)? {
                return Some(false);
            }
            // The test needs a passing version as well as a failing pin. A
            // preceding failure can mask the pin, and a trailing failure can
            // also make the supposedly passing version fail.
            let old_passes = yes_passes == before;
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
                    let (_, target) = pin(sibling)?;
                    let (before, after) = edit.branches(sibling);
                    let takes_arm = if old_passes { before? } else { after? };
                    let branch = if takes_arm { yes } else { no };
                    equal(&returned(branch, sibling)?, &target)
                })() == Some(true)
            };
            py::range_activation::closed_test_body(
                owner,
                test,
                row,
                &rows,
                (matches!(edit, Edit::Added(_)) && test.framework == py::PythonFramework::Unittest)
                    .then_some("assertEqual"),
                |_| false,
                sibling_passes,
            )
            .then_some(true)
        })();
        match distinguishes {
            Some(true) => {
                // Two calls on one line cannot be told apart by location.
                let sole_call = rows
                    .iter()
                    .filter(|other| other.file == row.file && other.line == row.line)
                    .count()
                    == 1;
                if sole_call || matches!(edit, Edit::Widened { .. }) {
                    witnessed.record(&row.file, row.line, sole_call.then_some(row.text.as_str()));
                    if let Edit::Added(flag) = &edit {
                        flag_inputs.extend(flag.inputs(row)?);
                    }
                }
            }
            Some(false) => {}
            None => unknown = true,
        }
    }
    let (old, new, direction) = match edit {
        Edit::Added(flag) => {
            // Keep the existing result unless an assertion notices the flag.
            // The unchanged comparison has no new boundary to ask for.
            crate::analysis::classify::sort_value_facts(&mut flag_inputs);
            return witnessed.has_locations().then(|| PythonBoundaryEvidence {
                activation: BoundaryActivation::Observed,
                discriminator: None,
                reason: format!(
                    "A strong return assertion distinguishes the branches because the added `{}` changes the condition for that call",
                    flag.flag
                ),
                observed_calls: witnessed,
                observed_values: flag_inputs,
            });
        }
        Edit::Widened {
            old,
            new,
            direction,
        } => (old, new, direction),
    };
    let discriminator = format!("{} {direction} {}", new.left, new.right);
    let observed_values = observed_arguments(&rows);
    let (activation, target, reason) = if witnessed.has_locations() {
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
    edit: &Edit<'_>,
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
        let names = py::module_value::keep_unshadowed(
            test,
            py::related_tests::owner_module_callees(test, owner),
        );
        let calls_owner = |call: &ast::ExprCall| {
            py::oracles::plain_dotted_name(&call.func).is_some_and(|name| names.contains(&name))
        };
        if matches!(edit, Edit::Added(_)) {
            // Python normalizes identifiers. A differently spelled binding in
            // the test module can replace even a plainly imported function.
            let bound = &test.constant_rebinding;
            if bound.module_opaque
                || bound
                    .module_bound
                    .iter()
                    .chain(bound.module_names.iter())
                    .chain(bound.attributes.iter())
                    .any(|name| !name.is_ascii())
                || py::module_value::names_may_differ(&test.body_text)
            {
                return None;
            }
            // For a length witness require a single literal call in the
            // equality itself. No projected, discarded or diagnostic call.
            let expected = py::range_activation::direct_pin(&row.text, test, |value, target| {
                let Expr::Call(call) = value else { return None };
                let argument = |expr: &Expr| match expr {
                    Expr::List(list) => list.elts.iter().all(|x| literal(x).is_some()),
                    Expr::Tuple(tuple) => tuple.elts.iter().all(|x| literal(x).is_some()),
                    _ => literal(expr).is_some(),
                };
                if !calls_owner(call)
                    || !py::range_activation::valid_owner_call_with(owner, call, argument)
                {
                    return None;
                }
                literal(target)
            })?;
            return Some((test, expected));
        }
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
        if !calls_owner(call)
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

fn return_value(expr: &Expr, row: &CallRow, defaults: Option<&ast::Arguments>) -> Option<Value> {
    let scalar = |expr: &Expr| match expr {
        Expr::Name(name) => {
            let binding = row.bindings.get(name.id.as_str())?;
            // Use the original default expression for a flag witness. Call
            // rows strip numeric separators, which can turn a name like _1
            // into 1. The assertion reader checks explicit literal arguments.
            if let Some(args) = defaults
                && binding.from_default
            {
                let parameter = args
                    .posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
                    .find(|parameter| parameter.def.arg == name.id)?;
                return literal(parameter.default.as_deref()?);
            }
            literal(&py::approx_band::parse_expression(&binding.value)?)
        }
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
mod tests;
