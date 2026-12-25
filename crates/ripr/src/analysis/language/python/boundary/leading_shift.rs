//! A parameter rebound by closed integer arithmetic before the changed
//! comparison (#20310).
//!
//! `count -= 1` followed by `if count > 5:` rebinds the compared parameter,
//! so the boundary reader answered "unknown" and the finding kept the oracle
//! verdict for any literal argument, on or off the boundary. A leading
//! `name -= 1`, `name = name * scale` or `name = max(0, min(name, 100)) // 10`
//! is closed integer arithmetic over the call's own literals: the value the
//! comparison reads can be computed for each call.
//!
//! The reading only withholds. When every strong call's computed value gives
//! the old and the new comparison the same result, no call is placed where
//! the edit shows. Anything else keeps the "rebound" answer, including a
//! call whose computed value does split the two versions.
//!
//! Narrow by construction: a plain, undecorated, non-recursive module-level
//! function whose body opens (after an optional docstring) with the one
//! rebinding, and binds the name nowhere else. The right-hand side may hold
//! integer literals, the name itself, parameters the body never rebinds,
//! `+`, `-`, `*`, `//`, unary minus, and positional `min`, `max` and `abs`
//! calls when the module binds none of those names. Every value it reads
//! must be an integer literal at the call; `/`, `**`, `%`, a float, a
//! keyword argument or any other name refuses.
//!
//! Static evidence only: this places a literal, it does not run the test.

use super::{Binding, CallRow, predicate_edit};
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::module_constants::{body_bound_names, body_rebinds_name};
use crate::analysis::language::python::related_tests::text_binds_name;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Constant, Expr, Mod, Operator, Stmt, UnaryOp};
use std::path::Path;

/// True when `operand` is rebound by leading closed integer arithmetic in
/// `owner` and the old and new comparison agree at every row's computed
/// value.
pub(super) fn every_row_agrees(
    owner_source: &str,
    owner: &PythonOwner,
    operand: &str,
    new_line: &str,
    old_line: Option<&str>,
    rows: &[CallRow],
) -> bool {
    let Some(old_line) = old_line else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    let Some(values) = leading_values(owner_source, owner, operand, rows) else {
        return false;
    };
    let computed: Option<Vec<CallRow>> = rows
        .iter()
        .zip(values)
        .map(|(row, value)| {
            let binding = row.bindings.get(operand)?;
            let mut row = row.clone();
            row.bindings.insert(
                operand.to_owned(),
                Binding {
                    value: value.to_string(),
                    from_default: binding.from_default,
                },
            );
            Some(row)
        })
        .collect();
    computed.is_some_and(|rows| {
        predicate_edit::literal_comparison_agrees(new_line, old_line, operand, &rows)
    })
}

/// The value `name` holds after the owner's leading rebinding, per row.
fn leading_values(
    owner_source: &str,
    owner: &PythonOwner,
    name: &str,
    rows: &[CallRow],
) -> Option<Vec<i128>> {
    if owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
        || owner.term_facts.calls_own_name()
    {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), owner_source) else {
        return None;
    };
    let text = SourceText::new(owner_source);
    let mut definitions = module.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let function = definitions.next()?;
    if definitions.next().is_some()
        || !function.decorator_list.is_empty()
        || line_for_range_start(&text, function.range) != owner.start_line
    {
        return None;
    }
    let mut body = function.body.as_slice();
    if let [Stmt::Expr(docstring), rest @ ..] = body
        && matches!(
            docstring.value.as_ref(),
            Expr::Constant(constant) if matches!(constant.value, Constant::Str(_))
        )
    {
        body = rest;
    }
    let (first, rest) = body.split_first()?;
    // `name OP= value` reads as `name = name OP value`.
    let (target, augmented, value) = match first {
        Stmt::AugAssign(shift) => (shift.target.as_ref(), Some(shift.op), shift.value.as_ref()),
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, None, assign.value.as_ref()),
            _ => return None,
        },
        _ => return None,
    };
    let Expr::Name(target) = target else {
        return None;
    };
    if target.id.as_str() != name
        || body_rebinds_name(rest, name)
        || body_bound_names(rest)?.iter().any(|bound| bound == name)
    {
        return None;
    }
    let scope = Scope {
        owner_source,
        owner,
        name,
    };
    rows.iter()
        .map(|row| {
            let right = scope.value(value, row)?;
            match augmented {
                Some(op) => apply(op, scope.parameter(name, row)?, right),
                None => Some(right),
            }
        })
        .collect()
}

struct Scope<'a> {
    owner_source: &'a str,
    owner: &'a PythonOwner,
    name: &'a str,
}

impl Scope<'_> {
    /// The integer literal a call binds to a parameter the expression may
    /// read: the rebound name itself, or a parameter the body never rebinds.
    fn parameter(&self, parameter: &str, row: &CallRow) -> Option<i128> {
        if parameter != self.name && !self.owner.term_facts.is_stable_parameter(parameter) {
            return None;
        }
        if !self
            .owner
            .parameters
            .iter()
            .any(|known| known.name == parameter)
        {
            return None;
        }
        row.bindings.get(parameter)?.value.parse().ok()
    }

    fn value(&self, expr: &Expr, row: &CallRow) -> Option<i128> {
        match expr {
            Expr::Constant(constant) => match &constant.value {
                Constant::Int(integer) => integer.to_string().parse().ok(),
                _ => None,
            },
            Expr::Name(parameter) => self.parameter(parameter.id.as_str(), row),
            Expr::UnaryOp(unary) if matches!(unary.op, UnaryOp::USub) => {
                self.value(&unary.operand, row)?.checked_neg()
            }
            Expr::BinOp(binary) => apply(
                binary.op,
                self.value(&binary.left, row)?,
                self.value(&binary.right, row)?,
            ),
            Expr::Call(call) => {
                let Expr::Name(callee) = call.func.as_ref() else {
                    return None;
                };
                let callee = callee.id.as_str();
                if !matches!(callee, "min" | "max" | "abs")
                    || !call.keywords.is_empty()
                    || self
                        .owner
                        .parameters
                        .iter()
                        .any(|parameter| parameter.name == callee)
                    || text_binds_name(self.owner_source, callee)
                {
                    return None;
                }
                let arguments: Option<Vec<i128>> = call
                    .args
                    .iter()
                    .map(|argument| self.value(argument, row))
                    .collect();
                let arguments = arguments?;
                match (callee, arguments.as_slice()) {
                    ("abs", [only]) => only.checked_abs(),
                    ("abs", _) | (_, [] | [_]) => None,
                    ("min", several) => several.iter().copied().min(),
                    (_, several) => several.iter().copied().max(),
                }
            }
            _ => None,
        }
    }
}

/// Python integer `+`, `-`, `*` and floor division.
fn apply(op: Operator, left: i128, right: i128) -> Option<i128> {
    match op {
        Operator::Add => left.checked_add(right),
        Operator::Sub => left.checked_sub(right),
        Operator::Mult => left.checked_mul(right),
        Operator::FloorDiv => {
            let quotient = left.checked_div(right)?;
            let remainder = left.checked_rem(right)?;
            if remainder != 0 && ((remainder < 0) != (right < 0)) {
                quotient.checked_sub(1)
            } else {
                Some(quotient)
            }
        }
        _ => None,
    }
}
