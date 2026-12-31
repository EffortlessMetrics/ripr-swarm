//! A helper that hands back what one call gives it, read as that call (#23136).
//!
//! `def run(size): return total(size)` adds nothing to `total(size)`, so
//! `assert run(3) == 0` checks `total(3)` as exactly as a test that spells it.
//! The call in the test is written out before extraction, and the test then
//! reads as if the helper were not there: no more credit than that, and no
//! less.
//!
//! A helper qualifies when it is a plain `def` of the module, or a name bound
//! once to a `lambda`, which the file otherwise only calls. Its body returns
//! one call built of names, literals, attributes and calls. A name bound just
//! before may be returned, or be what the returned call starts from
//! (`box = Box(n)`, `return box.left()`). Anything that could run other code,
//! choose a value or change one leaves the call as written.

use super::helpers::{Mentions, is_docstring, is_fixed_literal};
use super::{
    Edit, LINE_LIMIT, PASSES, any_expr, apply, file_rebinds_dynamically, names_bound_by,
    parameter_names, span, word_char,
};
use crate::analysis::language::python::module_constants::{
    visit_statement_exprs, visit_statements,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

struct Helper {
    parameters: Vec<(String, Option<String>)>,
    pieces: Vec<Piece>,
    /// The names it reads from its module.
    reads: BTreeSet<String>,
    /// How many calls it makes.
    calls: usize,
}

#[derive(Clone)]
enum Piece {
    Text(String),
    Parameter(usize),
}

/// The source with each such call of a test written out, or `None` when the
/// file has none.
pub(super) fn write_out(source: &str, body: &[Stmt]) -> Option<String> {
    let mut written = write_once(source, body)?;
    for _ in 1..PASSES {
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("written.py"), &written) else {
            return None;
        };
        let Some(next) = write_once(&written, &module.body) else {
            break;
        };
        written = next;
    }
    Some(written)
}

/// The helpers of `written` that `inlined` spells in their definition alone.
pub(super) fn no_longer_called(
    (written, written_body): (&str, &[Stmt]),
    (inlined, inlined_body): (&str, &[Stmt]),
) -> BTreeSet<String> {
    let helpers = collect(written, written_body);
    if helpers.is_empty() {
        return BTreeSet::new();
    }
    let left = Mentions::read(inlined, inlined_body, helpers.keys());
    helpers
        .into_keys()
        .filter(|name| left.places(name).len() == 1)
        .collect()
}

fn write_once(source: &str, body: &[Stmt]) -> Option<String> {
    let helpers = collect(source, body);
    if helpers.is_empty() || file_rebinds_dynamically(source, body) {
        return None;
    }
    let mut edits: Vec<Edit> = Vec::new();
    for stmt in body {
        let functions = match stmt {
            Stmt::ClassDef(class) => class.body.as_slice(),
            _ => std::slice::from_ref(stmt),
        };
        for function in functions {
            write_test(source, &helpers, function, &mut edits);
        }
    }
    apply(source, edits)
}

fn collect(source: &str, body: &[Stmt]) -> BTreeMap<String, Helper> {
    let mut helpers = BTreeMap::new();
    for stmt in body {
        let found = match stmt {
            Stmt::FunctionDef(function)
                if function.decorator_list.is_empty()
                    && !function.name.as_str().starts_with("test") =>
            {
                read_function(source, function).map(|helper| (function.name.to_string(), helper))
            }
            Stmt::Assign(assign) => match (assign.targets.as_slice(), &*assign.value) {
                ([Expr::Name(name)], Expr::Lambda(lambda)) => {
                    read_helper(source, &lambda.args, &[], &lambda.body)
                        .map(|helper| (name.id.to_string(), helper))
                }
                _ => None,
            },
            _ => None,
        };
        helpers.extend(found);
    }
    if !helpers.is_empty() {
        let mentions = Mentions::read(source, body, helpers.keys());
        helpers.retain(|name, _| defined_once_and_only_called(source, name, mentions.places(name)));
    }
    helpers
}

/// Whether the file spells `name` in one definition and in calls alone. Any
/// other mention may bind it again or replace it.
fn defined_once_and_only_called(source: &str, name: &str, places: &[usize]) -> bool {
    let mut definitions = 0;
    for &at in places {
        let head = source[..at].trim_end_matches([' ', '\t']);
        let rest = source[at + name.len()..].trim_start_matches([' ', '\t']);
        let line_starts = head.is_empty() || head.ends_with('\n');
        if head
            .strip_suffix("def")
            .is_some_and(|before| !before.ends_with(word_char))
            || line_starts
                && rest
                    .strip_prefix('=')
                    .is_some_and(|value| value.trim_start().starts_with("lambda"))
        {
            definitions += 1;
        } else if !rest.starts_with('(') || head.ends_with(['.', '@']) || head.ends_with("class") {
            return false;
        }
    }
    definitions == 1
}

fn read_function(source: &str, function: &ast::StmtFunctionDef) -> Option<Helper> {
    let body = match function.body.split_first() {
        Some((first, rest)) if is_docstring(first) => rest,
        _ => function.body.as_slice(),
    };
    let (last, bindings) = body.split_last()?;
    let Stmt::Return(returned) = last else {
        return None;
    };
    read_helper(source, &function.args, bindings, returned.value.as_deref()?)
}

fn read_helper(
    source: &str,
    args: &ast::Arguments,
    bindings: &[Stmt],
    returned: &Expr,
) -> Option<Helper> {
    if args.vararg.is_some()
        || args.kwarg.is_some()
        || !args.posonlyargs.is_empty()
        || !args.kwonlyargs.is_empty()
    {
        return None;
    }
    let mut helper = Helper {
        parameters: Vec::new(),
        pieces: Vec::new(),
        reads: BTreeSet::new(),
        calls: 0,
    };
    for arg in &args.args {
        let default = match arg.default.as_deref() {
            Some(default) if is_fixed_literal(default) => Some(one_line(source, default)?),
            Some(_) => return None,
            None => None,
        };
        helper.parameters.push((arg.def.arg.to_string(), default));
    }
    let mut held: Option<(String, Vec<Piece>)> = None;
    for binding in bindings {
        let Stmt::Assign(assign) = binding else {
            return None;
        };
        let [Expr::Name(name)] = assign.targets.as_slice() else {
            return None;
        };
        let name = name.id.to_string();
        if helper.parameters.iter().any(|(known, _)| *known == name) {
            return None;
        }
        let pieces = helper.read(source, &assign.value, held.as_ref())?;
        held = Some((name, pieces));
    }
    helper.pieces = helper.read(source, returned, held.as_ref())?;
    Some(helper)
}

impl Helper {
    /// `expr` with its parameters found, and the name `held` replaced by the
    /// value it was bound to, which `expr` must start from.
    fn read(
        &mut self,
        source: &str,
        expr: &Expr,
        held: Option<&(String, Vec<Piece>)>,
    ) -> Option<Vec<Piece>> {
        let is_held = |name: &str| held.is_some_and(|(known, _)| known == name);
        let starts_held = matches!(root_of(expr), Expr::Name(name) if is_held(name.id.as_str()));
        if any_expr(expr, |part| !is_plain(part))
            || held.is_some() != starts_held
            || !(matches!(expr, Expr::Call(_)) || starts_held)
        {
            return None;
        }
        let (start, end) = span(expr);
        let mut names: Vec<((usize, usize), String)> = Vec::new();
        any_expr(expr, |part| {
            match part {
                Expr::Name(name) => names.push((span(name), name.id.to_string())),
                Expr::Call(_) => self.calls += 1,
                _ => {}
            }
            false
        });
        names.sort_unstable();
        let mut pieces = Vec::new();
        let mut from = start;
        for (index, ((at, to), name)) in names.iter().enumerate() {
            let replacement = if is_held(name) {
                if index > 0 {
                    return None;
                }
                held?.1.clone()
            } else if let Some(parameter) =
                self.parameters.iter().position(|(known, _)| known == name)
            {
                vec![Piece::Parameter(parameter)]
            } else {
                self.reads.insert(name.clone());
                continue;
            };
            pieces.push(Piece::Text(source.get(from..*at)?.to_string()));
            pieces.extend(replacement);
            from = *to;
        }
        pieces.push(Piece::Text(source.get(from..end)?.to_string()));
        let on_one_line = pieces
            .iter()
            .all(|piece| !matches!(piece, Piece::Text(text) if text.contains('\n')));
        on_one_line.then_some(pieces)
    }

    /// What `call` runs, spelled in the test.
    fn written(&self, source: &str, call: &ast::ExprCall) -> Option<String> {
        if call.args.len() > self.parameters.len() {
            return None;
        }
        let mut given: Vec<Option<&Expr>> = vec![None; self.parameters.len()];
        for (slot, argument) in given.iter_mut().zip(&call.args) {
            *slot = Some(argument);
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?;
            let slot = self
                .parameters
                .iter()
                .position(|(known, _)| known == name.as_str())?;
            if given[slot].replace(&keyword.value).is_some() {
                return None;
            }
        }
        let mut values = Vec::new();
        let mut computed = 0;
        for (index, (_, default)) in self.parameters.iter().enumerate() {
            let uses = self
                .pieces
                .iter()
                .filter(|piece| matches!(piece, Piece::Parameter(used) if *used == index))
                .count();
            let Some(argument) = given[index] else {
                values.push(default.clone()?);
                continue;
            };
            if !(is_fixed_literal(argument) || matches!(argument, Expr::Name(_))) {
                // It runs once, and nothing else runs before it.
                computed += 1;
                if uses != 1 || computed > 1 || self.calls > 1 || !can_move(argument) {
                    return None;
                }
            }
            values.push(one_line(source, argument)?);
        }
        let mut text = String::new();
        for (at, piece) in self.pieces.iter().enumerate() {
            match piece {
                Piece::Text(part) => text.push_str(part),
                Piece::Parameter(index) => {
                    let value = values.get(*index)?;
                    // `n + 1` for `size` in `size.real` or `-size`.
                    if is_an_argument(&text, self.pieces.get(at + 1))
                        || value.chars().all(word_char)
                            && !value.starts_with(|first: char| first.is_ascii_digit())
                    {
                        text.push_str(value);
                    } else {
                        text.push_str(&format!("({value})"));
                    }
                }
            }
        }
        Some(text)
    }
}

/// What a chain of attributes and calls starts from.
fn root_of(expr: &Expr) -> &Expr {
    match expr {
        Expr::Attribute(read) => root_of(&read.value),
        Expr::Call(call) => root_of(&call.func),
        _ => expr,
    }
}

fn is_plain(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) | Expr::Attribute(_) | Expr::UnaryOp(_) => true,
        Expr::Call(call) => call.keywords.iter().all(|keyword| keyword.arg.is_some()),
        _ => false,
    }
}

/// Whether an argument means the same at the place its parameter is read.
fn can_move(argument: &Expr) -> bool {
    !any_expr(argument, |part| {
        matches!(
            part,
            Expr::Starred(_)
                | Expr::NamedExpr(_)
                | Expr::Await(_)
                | Expr::Yield(_)
                | Expr::YieldFrom(_)
                | Expr::JoinedStr(_)
        )
    })
}

/// The source of `expr`, which must stand on one line.
fn one_line(source: &str, expr: &Expr) -> Option<String> {
    let (start, end) = span(expr);
    let text = source.get(start..end)?;
    (!text.contains('\n')).then(|| text.to_string())
}

/// Whether what stands between `before` and `after` is a whole argument.
fn is_an_argument(before: &str, after: Option<&Piece>) -> bool {
    let ends = match after {
        Some(Piece::Text(text)) => text.trim_start().starts_with([')', ',']),
        Some(Piece::Parameter(_)) => false,
        None => true,
    };
    ends && before.trim_end().ends_with(['(', ',', '='])
}

/// Writes out the helper calls of one test.
fn write_test(
    source: &str,
    helpers: &BTreeMap<String, Helper>,
    function: &Stmt,
    edits: &mut Vec<Edit>,
) {
    let (name, args, body) = match function {
        Stmt::FunctionDef(test) => (&test.name, &test.args, &test.body),
        Stmt::AsyncFunctionDef(test) => (&test.name, &test.args, &test.body),
        _ => return,
    };
    if !name.as_str().starts_with("test") {
        return;
    }
    let mut calls: Vec<((usize, usize), String)> = Vec::new();
    visit_statements(body, &mut |stmt| {
        visit_statement_exprs(stmt, &mut |expr| {
            if let Expr::Call(call) = expr
                && let Expr::Name(callee) = &*call.func
                && let Some(helper) = helpers.get(callee.id.as_str())
                && let (start, end) = span(call)
                // The parts of an f-string do not say where they stand.
                && source.get(start..end).is_some_and(|text| {
                    text.starts_with(callee.id.as_str()) && text.ends_with(')') && !text.contains('\n')
                })
                && let Some(text) = helper.written(source, call)
            {
                calls.push(((start, end), text));
            }
        });
    });
    if calls.is_empty() {
        return;
    }
    // A name the test binds itself hides the helper, or what the helper reads.
    let Some(bound) = every_name_bound(args, body) else {
        return;
    };
    calls.sort_unstable_by_key(|((start, end), _)| (*start, std::cmp::Reverse(*end)));
    let mut written_to = 0;
    for ((start, end), text) in calls {
        let hidden = helpers.iter().any(|(name, helper)| {
            source[start..].starts_with(name.as_str())
                && !source[start + name.len()..].starts_with(word_char)
                && (bound.contains(name) || !helper.reads.is_disjoint(&bound))
        });
        // A call inside another one waits for the next pass.
        if hidden || start < written_to || end - start + text.len() > LINE_LIMIT {
            continue;
        }
        written_to = end;
        edits.push(Edit {
            start,
            end,
            text,
            calls_helpers: true,
        });
    }
}

/// Every name bound anywhere in a test, those of nested functions, lambdas and
/// comprehensions included. `None` when the test binds names this does not
/// read.
fn every_name_bound(args: &ast::Arguments, body: &[Stmt]) -> Option<BTreeSet<String>> {
    let mut names = names_bound_by(body)?;
    names.extend(parameter_names(args));
    visit_statements(body, &mut |stmt| {
        match stmt {
            Stmt::FunctionDef(function) => names.extend(parameter_names(&function.args)),
            Stmt::AsyncFunctionDef(function) => names.extend(parameter_names(&function.args)),
            _ => {}
        }
        visit_statement_exprs(stmt, &mut |expr| match expr {
            Expr::Lambda(lambda) => names.extend(parameter_names(&lambda.args)),
            Expr::Name(name) if !matches!(name.ctx, ExprContext::Load) => {
                names.insert(name.id.to_string());
            }
            _ => {}
        });
    });
    Some(names)
}

#[cfg(test)]
mod tests;
