//! Whether a `for` loop's iterable is shown to enter its body for one call row
//! (#21452).

use super::super::PythonOwner;
use super::super::boundary::{CallRow, empty_collection_length, resolve_operand};
use super::super::module_constants::{PythonModuleConstant, mentions_identifier};
use rustpython_parser::Parse;
use rustpython_parser::ast::{self, Expr, Ranged};

/// `Some(true)` when the iterable certainly has an element, `Some(false)` when
/// it is certainly empty, `None` when static evidence cannot tell.
pub(super) fn loop_iterable_enters(
    iterable: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner: &PythonOwner,
    owner_source: &str,
    loop_line: usize,
) -> Option<bool> {
    if iterable_depends_on_unreliable_names(owner, owner_source, loop_line, iterable) {
        return None;
    }
    let compact: String = iterable.split_whitespace().collect();
    if let Some(length) = empty_collection_length(&compact) {
        return Some(length > 0);
    }
    let expr = Expr::parse(&compact, "<loop-iter>").ok()?;
    expr_enters(
        &expr,
        &compact,
        row,
        constants,
        owner,
        owner_source,
        loop_line,
    )
}

fn iterable_depends_on_unreliable_names(
    owner: &PythonOwner,
    owner_source: &str,
    loop_line: usize,
    iterable: &str,
) -> bool {
    let compact: String = iterable.split_whitespace().collect();
    let Ok(expr) = Expr::parse(&compact, "<loop-iter-names>") else {
        return true;
    };
    let mut names = Vec::new();
    expr_parameter_names(&expr, &mut names);
    let parameters: std::collections::BTreeSet<&str> = owner
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    names.iter().any(|name| {
        iterable_name_unreliable_before(owner_source, owner.start_line, loop_line, name)
            || parameters.contains(name.as_str())
                && super::parameter_rebound_before(
                    owner_source,
                    owner.start_line,
                    loop_line,
                    name,
                )
    })
}

/// Before a `for` loop, a name used in its iterable may no longer match an
/// assignment spelling such as `[]` after in-place updates or calls that take
/// the name as an argument (#21452).
pub(super) fn iterable_name_unreliable_before(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
) -> bool {
    owner_inplace_mutation_before(owner_source, owner_start, loop_line, name)
        || name_passed_to_call_before_loop(owner_source, owner_start, loop_line, name)
}

fn owner_inplace_mutation_before(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
) -> bool {
    let owner_start = super::def_header_end(owner_source, owner_start, loop_line.saturating_add(1))
        .unwrap_or(owner_start);
    let lines: Vec<&str> = owner_source.lines().collect();
    const METHODS: &[&str] = &[
        "extend",
        "append",
        "insert",
        "clear",
        "pop",
        "remove",
        "sort",
        "reverse",
        "update",
        "setdefault",
        "popitem",
        "add",
        "discard",
    ];
    METHODS.iter().any(|method| {
        lines
            .get(owner_start..loop_line)
            .unwrap_or(&[])
            .iter()
            .any(|line| line.contains(&format!("{name}.{method}")))
    }) || lines
        .get(owner_start..loop_line)
        .unwrap_or(&[])
        .iter()
        .any(|line| {
            mentions_identifier(line, name)
                && (line.contains(&format!("{name} +="))
                    || line.contains(&format!("{name} *="))
                    || line.contains(&format!("{name} |="))
                    || line.contains(&format!("{name} &="))
                    || line.contains(&format!("{name} ^=")))
        })
}

fn name_passed_to_call_before_loop(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
) -> bool {
    let owner_start = super::def_header_end(owner_source, owner_start, loop_line.saturating_add(1))
        .unwrap_or(owner_start);
    let lines: Vec<&str> = owner_source.lines().collect();
    lines
        .get(owner_start..loop_line)
        .unwrap_or(&[])
        .iter()
        .any(|line| {
            if !mentions_identifier(line, name) || !line.contains('(') {
                return false;
            }
            let trimmed = line.trim();
            if trimmed
                .strip_prefix("return ")
                .is_some_and(|rest| rest.trim() == name)
            {
                return false;
            }
            for prefix in ["if ", "elif ", "while ", "assert "] {
                if trimmed.starts_with(prefix) && line_contains_plain_name_use(trimmed, name) {
                    return false;
                }
            }
            line_mentions_name_in_call_argument(line, name)
        })
}

fn line_contains_plain_name_use(line: &str, name: &str) -> bool {
    // A guard/header line may mention the name without mutating it (`if items:`).
    mentions_identifier(line, name) && !line.contains(&format!("{name}(")) && !line.contains('.')
}

fn line_mentions_name_in_call_argument(line: &str, name: &str) -> bool {
    if line.contains(&format!("{name}.")) {
        return false;
    }
    [
        format!("({name})"),
        format!("({name},"),
        format!(", {name})"),
        format!(", {name},"),
        format!(" {name})"),
        format!("({name} "),
    ]
    .iter()
    .any(|pattern| line.contains(pattern))
}

fn expr_parameter_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Attribute(attribute) => expr_parameter_names(&attribute.value, out),
        Expr::Call(call) => {
            expr_parameter_names(&call.func, out);
            for argument in &call.args {
                expr_parameter_names(argument, out);
            }
            for keyword in &call.keywords {
                expr_parameter_names(&keyword.value, out);
            }
        }
        Expr::BinOp(binary) => {
            expr_parameter_names(&binary.left, out);
            expr_parameter_names(&binary.right, out);
        }
        Expr::UnaryOp(unary) => expr_parameter_names(&unary.operand, out),
        Expr::Subscript(subscript) => {
            expr_parameter_names(&subscript.value, out);
            expr_parameter_names(&subscript.slice, out);
        }
        _ => {}
    }
}

fn expr_enters(
    expr: &Expr,
    source: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner: &PythonOwner,
    owner_source: &str,
    loop_line: usize,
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
                return loop_iterable_enters(
                    arg.trim(),
                    row,
                    constants,
                    owner,
                    owner_source,
                    loop_line,
                );
            }
            for suffix in [".values", ".keys", ".items"] {
                if let Some(base) = callee.strip_suffix(suffix) {
                    let base = base.trim();
                    if iterable_name_unreliable_before(
                        owner_source,
                        owner.start_line,
                        loop_line,
                        base,
                    ) {
                        return None;
                    }
                    return parameter_non_empty(base, row, constants);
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
