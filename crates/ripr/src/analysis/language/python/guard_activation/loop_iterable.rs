//! Whether a `for` loop's iterable is shown to enter its body for one call row
//! (#21452).

use super::super::PythonOwner;
use super::super::arm_activation::builtin_names_intact;
use super::super::boundary::{CallRow, empty_collection_length, resolve_operand};
use super::super::module_constants::{PythonModuleConstant, mentions_identifier};
use rustpython_parser::Parse;
use rustpython_parser::ast::{self, Expr, ExprContext, Ranged, Stmt};
use rustpython_parser::{Mode, parse};
use std::collections::BTreeSet;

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
    if iterable_names_unproven(owner, owner_source, loop_line, iterable) {
        return None;
    }
    let compact: String = iterable.split_whitespace().collect();
    if let Some(builtin) = shadowed_empty_collection_builtin(&compact)
        && !builtin_names_intact(owner, owner_source, &[builtin])
    {
        return None;
    }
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

fn iterable_names_unproven(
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
    let parameters: BTreeSet<&str> = owner
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    names.iter().any(|name| {
        !name_readable_at_loop(owner_source, owner.start_line, loop_line, name, &parameters)
    })
}

/// A parameter is readable only when it is not mentioned between the header
/// and the loop; a local only when it appears once as a plain literal assign.
fn name_readable_at_loop(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
    parameters: &BTreeSet<&str>,
) -> bool {
    if parameters.contains(name) {
        return parameter_unmentioned_before_loop(owner_source, owner_start, loop_line, name);
    }
    local_single_plain_literal_assign(owner_source, owner_start, loop_line, name).is_some()
}

fn parameter_unmentioned_before_loop(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
) -> bool {
    !region_lines(owner_source, owner_start, loop_line)
        .iter()
        .any(|line| mentions_identifier(line, name))
}

fn local_single_plain_literal_assign(
    owner_source: &str,
    owner_start: usize,
    loop_line: usize,
    name: &str,
) -> Option<String> {
    let loop_line = loop_line.saturating_add(1);
    let module = parse(owner_source, Mode::Module, "<owner-local>").ok()?;
    let ast::Mod::Module(module) = module else {
        return None;
    };
    let function_body = owner_function_body(owner_source, &module.body, owner_start)?;
    let mut literal = None;
    for statement in function_body {
        let range = std::ops::Range::<usize>::from(statement.range());
        let stmt_line = line_index_of(owner_source, range.start).saturating_add(1);
        if stmt_line >= loop_line {
            break;
        }
        let stmt_text = owner_source.get(range)?;
        if let Stmt::Assign(assign) = statement {
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                if mentions_identifier(stmt_text, name) {
                    return None;
                }
                continue;
            };
            if target.id.as_str() != name || target.ctx != ExprContext::Store {
                if mentions_identifier(stmt_text, name) {
                    return None;
                }
                continue;
            }
            let value = owner_source.get(
                usize::from(assign.value.range().start())..usize::from(assign.value.range().end()),
            )?;
            if literal.is_some() {
                return None;
            }
            literal = Some(value.trim().to_string());
            continue;
        }
        if literal.is_some() && mentions_identifier(stmt_text, name) {
            return None;
        }
    }
    literal.filter(|value| plain_literal_assign_rhs(value))
}

fn owner_function_body<'a>(
    source: &str,
    body: &'a [Stmt],
    owner_start_line: usize,
) -> Option<&'a [Stmt]> {
    body.iter().find_map(|statement| match statement {
        Stmt::FunctionDef(def) => {
            let line = line_index_of(source, usize::from(def.range().start())).saturating_add(1);
            (line == owner_start_line).then_some(def.body.as_slice())
        }
        Stmt::AsyncFunctionDef(def) => {
            let line = line_index_of(source, usize::from(def.range().start())).saturating_add(1);
            (line == owner_start_line).then_some(def.body.as_slice())
        }
        _ => None,
    })
}

fn line_index_of(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

fn plain_literal_assign_rhs(value: &str) -> bool {
    if value.contains(":=") || value.contains('(') {
        return false;
    }
    ![
        "+=", "-=", "*=", "/=", "//=", "%=", "**=", "|=", "&=", "^=", "<<=", ">>=",
    ]
    .iter()
    .any(|op| value.contains(op))
}

fn shadowed_empty_collection_builtin(compact: &str) -> Option<&'static str> {
    match compact {
        "list()" => Some("list"),
        "set()" => Some("set"),
        "dict()" => Some("dict"),
        "iter([])" => Some("iter"),
        "range(0)" | "range(0,0)" => Some("range"),
        _ => None,
    }
}

/// Lines from the end of the owner's header up to (not including) the loop,
/// using the same 0-based line indices as [`super::earlier_exits::read_loop`].
fn region_lines(owner_source: &str, owner_start: usize, loop_line: usize) -> Vec<&str> {
    let body_start = super::def_header_end(owner_source, owner_start, loop_line.saturating_add(1))
        .unwrap_or(owner_start);
    let lines: Vec<&str> = owner_source.lines().collect();
    let end = loop_line.min(lines.len());
    if body_start >= end {
        return Vec::new();
    }
    lines.get(body_start..end).unwrap_or(&[]).to_vec()
}

fn expr_parameter_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Attribute(attribute) => expr_parameter_names(&attribute.value, out),
        Expr::Call(call) => {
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
        Expr::Name(name) => {
            if let Some(literal) = local_single_plain_literal_assign(
                owner_source,
                owner.start_line,
                loop_line,
                name.id.as_str(),
            ) {
                return empty_collection_length(&literal.split_whitespace().collect::<String>())
                    .map(|length| length > 0);
            }
            parameter_non_empty(name.id.as_str(), row, constants)
        }
        Expr::Call(call) if call.keywords.is_empty() => {
            let callee = slice(source, &call.func)?;
            if matches!(callee, "range" | "list" | "set" | "tuple" | "dict" | "iter")
                && !builtin_names_intact(owner, owner_source, &[callee])
            {
                return None;
            }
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
                    if !name_readable_at_loop(
                        owner_source,
                        owner.start_line,
                        loop_line,
                        base,
                        &owner
                            .parameters
                            .iter()
                            .map(|parameter| parameter.name.as_str())
                            .collect(),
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
