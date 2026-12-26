//! `@overload` stubs (#21265).
//!
//! `@overload def f(a: int) -> int: ...` only describes `f` to a type
//! checker. The definition of `f` that follows replaces it, so no call runs
//! it and an edit there has no behavior for a test to notice. Its lines yield
//! no probe, like the lines under `if TYPE_CHECKING:` (#14156).
//!
//! The recognizer is closed. The decorator must be the `overload` of `typing`
//! or `typing_extensions`, imported once at the top level; the body must be a
//! docstring, `...` or `pass`; the defaults must be constants; and the stubs
//! must stand directly before the definition that replaces them.

use super::forwarding_decorator::module_name_bound_once;
use super::module_constants::visit_statements;
use super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::ops::RangeInclusive;
use std::path::Path;

const TYPING_MODULES: [&str; 2] = ["typing", "typing_extensions"];

/// One-based line spans of every `@overload` stub in `source`, decorators
/// included. Empty when the file has none or does not parse.
pub(super) fn overload_stub_line_ranges(path: &Path, source: &str) -> Vec<RangeInclusive<usize>> {
    if !source.contains("overload") {
        return Vec::new();
    }
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return Vec::new();
    };
    let spellings: Vec<String> = typing_overload_spellings(&module.body)
        .into_iter()
        .filter(|name| module_name_bound_once(name, source))
        .collect();
    if spellings.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    collect_block(source, &module.body, &spellings, &mut ranges);
    visit_statements(&module.body, &mut |statement| {
        for block in blocks(statement) {
            collect_block(source, block, &spellings, &mut ranges);
        }
    });
    ranges
}

/// The statement lists inside `statement` that may hold a definition.
fn blocks(statement: &Stmt) -> Vec<&[Stmt]> {
    match statement {
        Stmt::ClassDef(class) => vec![&class.body],
        Stmt::FunctionDef(function) => vec![&function.body],
        Stmt::AsyncFunctionDef(function) => vec![&function.body],
        Stmt::If(branch) => vec![&branch.body, &branch.orelse],
        _ => Vec::new(),
    }
}

/// How the module spells the `overload` of `typing`: `overload`,
/// `typing.overload`, `t.overload`.
fn typing_overload_spellings(statements: &[Stmt]) -> Vec<String> {
    let mut spellings = Vec::new();
    for statement in statements {
        match statement {
            Stmt::Import(import) => {
                for alias in &import.names {
                    if TYPING_MODULES.contains(&alias.name.as_str()) {
                        let local = alias.asname.as_ref().unwrap_or(&alias.name);
                        spellings.push(format!("{local}.overload"));
                    }
                }
            }
            Stmt::ImportFrom(import)
                if import.level.is_none_or(|level| level.to_u32() == 0)
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|module| TYPING_MODULES.contains(&module.as_str())) =>
            {
                for alias in &import.names {
                    if alias.name.as_str() == "overload" {
                        let local = alias.asname.as_ref().unwrap_or(&alias.name);
                        spellings.push(local.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    spellings
}

/// A function definition, synchronous or not.
struct Definition<'a> {
    name: &'a str,
    decorators: &'a [Expr],
    arguments: &'a ast::Arguments,
    body: &'a [Stmt],
}

fn definition(statement: &Stmt) -> Option<Definition<'_>> {
    match statement {
        Stmt::FunctionDef(function) => Some(Definition {
            name: function.name.as_str(),
            decorators: &function.decorator_list,
            arguments: &function.args,
            body: &function.body,
        }),
        Stmt::AsyncFunctionDef(function) => Some(Definition {
            name: function.name.as_str(),
            decorators: &function.decorator_list,
            arguments: &function.args,
            body: &function.body,
        }),
        _ => None,
    }
}

/// Adds the stubs of one statement list. A run of stubs counts only when the
/// next statement defines the same name again.
fn collect_block(
    source: &str,
    statements: &[Stmt],
    spellings: &[String],
    ranges: &mut Vec<RangeInclusive<usize>>,
) {
    let mut run: Vec<(&str, RangeInclusive<usize>)> = Vec::new();
    for statement in statements {
        let Some(found) = definition(statement) else {
            run.clear();
            continue;
        };
        if run.last().is_some_and(|(name, _)| *name != found.name) {
            run.clear();
        }
        if is_overload(&found, spellings) {
            if is_stub(&found) {
                let first = found
                    .decorators
                    .iter()
                    .map(|decorator| usize::from(decorator.range().start()))
                    .chain([usize::from(statement.range().start())])
                    .min()
                    .unwrap_or_default();
                let last = usize::from(statement.range().end());
                run.push((found.name, line_at(source, first)..=line_at(source, last)));
            } else {
                run.clear();
            }
            continue;
        }
        ranges.extend(run.drain(..).map(|(_, range)| range));
    }
}

/// Whether the definition carries `@overload`, beside at most the builtin
/// method decorators.
fn is_overload(found: &Definition<'_>, spellings: &[String]) -> bool {
    found.decorators.iter().any(|decorator| {
        super::expr_full_name(decorator)
            .is_some_and(|name| !matches!(decorator, Expr::Call(_)) && spellings.contains(&name))
    })
}

fn is_stub(found: &Definition<'_>) -> bool {
    let arguments = found.arguments;
    let defaults_are_constant = arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .filter_map(|argument| argument.default.as_deref())
        .all(is_constant);
    let decorators_are_plain = found.decorators.iter().all(|decorator| match decorator {
        Expr::Name(name) => {
            matches!(name.id.as_str(), "staticmethod" | "classmethod")
                || name.id.ends_with("overload")
        }
        Expr::Attribute(attribute) => attribute.attr.as_str() == "overload",
        _ => false,
    });
    defaults_are_constant
        && decorators_are_plain
        && found.body.iter().all(|statement| match statement {
            Stmt::Pass(_) => true,
            Stmt::Expr(expression) => matches!(expression.value.as_ref(), Expr::Constant(_)),
            _ => false,
        })
}

fn is_constant(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::UnaryOp(operation) => is_constant(&operation.operand),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_constant),
        _ => false,
    }
}

fn line_at(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |before| before.matches('\n').count() + 1)
}
