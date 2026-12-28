//! Whether a `for` loop's iterable is shown to enter its body for one call row
//! (#21452).

use super::super::boundary::{CallRow, empty_collection_length, resolve_operand};
use super::super::module_constants::PythonModuleConstant;
use rustpython_parser::Parse;
use rustpython_parser::ast::{self, Expr, Ranged};

/// `Some(true)` when the iterable certainly has an element, `Some(false)` when
/// it is certainly empty, `None` when static evidence cannot tell.
pub(super) fn loop_iterable_enters(
    iterable: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let compact: String = iterable.split_whitespace().collect();
    if let Some(length) = empty_collection_length(&compact) {
        return Some(length > 0);
    }
    let expr = Expr::parse(&compact, "<loop-iter>").ok()?;
    expr_enters(&expr, &compact, row, constants)
}

fn expr_enters(
    expr: &Expr,
    source: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    match expr {
        Expr::Name(name) => parameter_non_empty(name.id.as_str(), row, constants),
        Expr::Call(call) if call.keywords.is_empty() => {
            let callee = slice(source, &call.func)?;
            if callee == "range" {
                return range_enters(&call.args, source, row, constants);
            }
            if matches!(callee, "list" | "set" | "tuple" | "dict" | "iter") && call.args.len() == 1
            {
                let arg = slice(source, &call.args[0])?;
                return loop_iterable_enters(arg.trim(), row, constants);
            }
            for suffix in [".values", ".keys", ".items"] {
                if let Some(base) = callee.strip_suffix(suffix) {
                    return parameter_non_empty(base.trim(), row, constants);
                }
            }
            None
        }
        _ => None,
    }
}

fn parameter_non_empty(
    name: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    if let Some(elements) = row.elements.get(name) {
        return Some(!elements.is_empty());
    }
    if let Some(length) = row.lengths.get(name) {
        return Some(*length > 0);
    }
    resolve_operand(name, row, constants)
        .and_then(|value| empty_collection_length(&value).map(|length| length > 0))
}

fn range_enters(
    args: &[Expr],
    source: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<bool> {
    let values: Vec<i64> = args
        .iter()
        .map(|arg| operand_integer(arg, source, row, constants))
        .collect::<Option<_>>()?;
    let (start, stop, step) = match values.as_slice() {
        [stop] => (0, *stop, 1),
        [start, stop] => (*start, *stop, 1),
        [start, stop, step] => (*start, *stop, *step),
        _ => return None,
    };
    if step == 0 {
        return None;
    }
    Some((step > 0 && start < stop) || (step < 0 && start > stop))
}

fn operand_integer(
    expr: &Expr,
    source: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<i64> {
    match expr {
        Expr::Constant(value) if matches!(value.value, ast::Constant::Int(_)) => {
            slice(source, expr)?.parse().ok()
        }
        Expr::Name(name) => resolve_operand(name.id.as_str(), row, constants)?
            .parse()
            .ok(),
        _ => slice(source, expr)?.parse().ok(),
    }
}

fn slice<'a>(source: &'a str, expr: &Expr) -> Option<&'a str> {
    source.get(usize::from(expr.range().start())..usize::from(expr.range().end()))
}
