//! Test-local helpers, read as the statements they run (#9636, #21506).
//!
//! A test that calls a same-file `check_x(50, True)` whose body is only
//! `assert x(score) == want` runs exactly the assert the helper holds, with
//! the call's arguments in place of the parameters. The test-extraction
//! machinery reads assertions out of a test's own body, so such a test read as
//! "0 related tests" and abstained.
//!
//! Unlike `helper_assertions` (#9419, #9711), this is a same-file source
//! rewrite that runs first, so `helper_assertions` then sees no call to
//! resolve.
//!
//! This pass rewrites the file's source before extraction: a helper call that
//! is a whole statement of a test becomes the helper's statements, `;`-joined
//! where the call stood. Every other line keeps its number. The rewrite adds no
//! finding kind and no credit of its own: the test then reads exactly as if
//! the helper's code had been written inline, so a weak or unrecognised assert
//! is no stronger than there. It is made only where both spellings run the
//! same code; `helpers` says which helpers qualify and how each argument may
//! be placed. Any other call stays as written.
//!
//! A helper defined in another file is never inlined (#9419 owns that case),
//! nor is one that returns a value: `value_helpers` relates those (#15350).

mod helpers;

use super::module_constants::{visit_statement_exprs, visit_statements, walk_expr};
use super::source_facts::parse_module_result;
use helpers::{Helper, HelperScope, collect_helpers, helper_named_by};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A helper that calls a helper is read one call further per pass.
const PASSES: usize = 3;

/// The source with each provable helper call of a test replaced by what the
/// helper runs, or `None` when nothing qualifies.
pub(super) fn inline_test_helpers(source: &str, body: &[Stmt]) -> Option<String> {
    let mut rewritten = inline_once(source, body)?;
    for _ in 1..PASSES {
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("inlined.py"), &rewritten)
        else {
            break;
        };
        let Some(next) = inline_once(&rewritten, &module.body) else {
            break;
        };
        rewritten = next;
    }
    Some(finish(source, rewritten))
}

fn inline_once(source: &str, body: &[Stmt]) -> Option<String> {
    if file_rebinds_dynamically(source, body) {
        return None;
    }
    let helpers = collect_helpers(source, body);
    if helpers.is_empty() {
        return None;
    }
    let mut edits: Vec<Edit> = Vec::new();
    for stmt in body {
        if let Stmt::ClassDef(class) = stmt {
            for member in &class.body {
                inline_test(
                    source,
                    &helpers,
                    Some(class.name.as_str()),
                    member,
                    &mut edits,
                );
            }
        } else {
            inline_test(source, &helpers, None, stmt, &mut edits);
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut rewritten = source.to_string();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    for edit in edits {
        rewritten.replace_range(edit.start..edit.end, &edit.text);
    }
    Some(rewritten)
}

/// Test-only seam: a source carrying the marker gets a rewrite that cannot
/// parse, to exercise the caller's fall-back to the original source.
#[cfg(test)]
fn finish(source: &str, rewritten: String) -> String {
    if source.contains("ripr-test-force-parse-failure") {
        format!("{rewritten}\n)(")
    } else {
        rewritten
    }
}

#[cfg(not(test))]
fn finish(_source: &str, rewritten: String) -> String {
    rewritten
}

/// Whether the file may bind a name that is not spelled at the binding. An
/// attribute writer that names its target in a string is read: a helper's own
/// name in such a string is a mention `helpers` refuses.
fn file_rebinds_dynamically(source: &str, body: &[Stmt]) -> bool {
    if [
        "globals(",
        "exec(",
        "eval(",
        "import *",
        "__getattr__",
        "__getattribute__",
        "__dict__",
    ]
    .iter()
    .any(|needle| source.contains(needle))
    {
        return true;
    }
    if !source.contains("setattr") {
        return false;
    }
    let mut unread = false;
    visit_statements(body, &mut |stmt| {
        visit_statement_exprs(stmt, &mut |expr| {
            let Expr::Call(call) = expr else { return };
            let callee = match &*call.func {
                Expr::Name(name) => name.id.as_str(),
                Expr::Attribute(attribute) => attribute.attr.as_str(),
                _ => return,
            };
            unread |= callee == "setattr" && !call.args.iter().take(2).any(is_string);
        });
    });
    unread
}

fn is_string(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_)))
}

fn span(node: &impl Ranged) -> (usize, usize) {
    let range = node.range();
    (usize::from(range.start()), usize::from(range.end()))
}

/// One replacement of the source bytes `start..end`.
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

/// What a test function binds and spells, for placing a helper's code in it.
struct TestScope<'a> {
    text: &'a str,
    bound: BTreeSet<String>,
    /// Helper locals already written into this test by this pass.
    introduced: BTreeSet<String>,
}

fn inline_test(
    source: &str,
    helpers: &BTreeMap<HelperScope, Helper>,
    class: Option<&str>,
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
    let Some(bound) = names_bound_in(args, body) else {
        return;
    };
    let (start, end) = span(function);
    let mut scope = TestScope {
        text: source.get(start..end).unwrap_or_default(),
        bound,
        introduced: BTreeSet::new(),
    };
    visit_own_statements(body, &mut |statement| {
        if let Some(edit) = statement_edit(source, helpers, class, &mut scope, statement) {
            edits.push(edit);
        }
    });
}

/// A statement that is one helper call, replaced by the helper's statements.
fn statement_edit(
    source: &str,
    helpers: &BTreeMap<HelperScope, Helper>,
    class: Option<&str>,
    scope: &mut TestScope,
    statement: &Stmt,
) -> Option<Edit> {
    let Stmt::Expr(expr) = statement else {
        return None;
    };
    let Expr::Call(call) = &*expr.value else {
        return None;
    };
    let helper = helpers.get(&helper_named_by(call, class)?)?;
    let (start, end) = span(statement);
    // The statement must be alone on its lines: a `;`-joined sibling or a
    // one-line suite keeps its own text.
    if !statement_owns_its_lines(source, start, end)
        || helper
            .introduces
            .iter()
            .any(|local| scope.introduced.contains(local) || contains_word(scope.text, local))
    {
        return None;
    }
    let mut text = helper.statements(source, call, &scope.bound)?;
    let lines = source[start..end].matches('\n').count();
    text.push_str(&"\n".repeat(lines));
    scope.introduced.extend(helper.introduces.iter().cloned());
    Some(Edit { start, end, text })
}

/// The statements of a function's own scope, nested blocks included and
/// nested functions and classes left out.
fn visit_own_statements(body: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    let mut nested: Vec<(usize, usize)> = Vec::new();
    visit_statements(body, &mut |stmt| {
        let (start, end) = span(stmt);
        if nested.iter().any(|(from, to)| *from <= start && end <= *to) {
            return;
        }
        if matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        ) {
            nested.push((start, end));
            return;
        }
        visit(stmt);
    });
}

/// Every name a function may bind, its parameters included and nested scopes
/// counted as its own. `None` when a `match` binds names this does not read.
fn names_bound_in(args: &ast::Arguments, body: &[Stmt]) -> Option<BTreeSet<String>> {
    let mut names: BTreeSet<String> = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.to_string()))
        .collect();
    let mut readable = true;
    visit_statements(body, &mut |stmt| {
        match stmt {
            Stmt::FunctionDef(function) => {
                names.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                names.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                names.insert(class.name.to_string());
            }
            Stmt::Import(import) => names.extend(import.names.iter().map(bound_by_import)),
            Stmt::ImportFrom(import) => names.extend(import.names.iter().map(bound_by_import)),
            Stmt::Global(global) => names.extend(global.names.iter().map(ToString::to_string)),
            Stmt::Nonlocal(outer) => names.extend(outer.names.iter().map(ToString::to_string)),
            Stmt::Try(attempt) => names.extend(handler_names(&attempt.handlers)),
            Stmt::TryStar(attempt) => names.extend(handler_names(&attempt.handlers)),
            Stmt::Match(_) => readable = false,
            _ => {}
        }
        visit_statement_exprs(stmt, &mut |expr| {
            if let Expr::Name(name) = expr
                && !matches!(name.ctx, ExprContext::Load)
            {
                names.insert(name.id.to_string());
            }
        });
    });
    readable.then_some(names)
}

fn bound_by_import(alias: &ast::Alias) -> String {
    let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
    name.split('.').next().unwrap_or_default().to_string()
}

fn handler_names(handlers: &[ast::ExceptHandler]) -> impl Iterator<Item = String> + '_ {
    handlers.iter().filter_map(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler.name.as_ref().map(ToString::to_string)
    })
}

fn statement_owns_its_lines(source: &str, start: usize, end: usize) -> bool {
    let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
    let rest = source[end..line_end].trim();
    source[line_start..start].trim().is_empty() && (rest.is_empty() || rest.starts_with('#'))
}

/// `text` on one line, or `None` when joining its lines could change it.
fn on_one_line(text: &str) -> Option<Cow<'_, str>> {
    if !text.contains('\n') {
        return Some(Cow::Borrowed(text));
    }
    if text.contains(['#', '\\']) || text.contains("\"\"\"") || text.contains("'''") {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    Some(Cow::Owned(lines.join(" ")))
}

fn word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn contains_word(text: &str, word: &str) -> bool {
    words(text, word).next().is_some()
}

/// The start of each whole-word `word` in `text`.
fn words<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(word).filter_map(move |(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        (!before.is_some_and(word_char) && !after.is_some_and(word_char)).then_some(at)
    })
}

/// Whether `expr`, itself included, holds an expression that `matches`.
fn any_expr(expr: &Expr, mut matches: impl FnMut(&Expr) -> bool) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |inner| found |= matches(inner));
    found
}
