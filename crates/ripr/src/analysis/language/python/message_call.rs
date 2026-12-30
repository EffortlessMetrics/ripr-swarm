//! A changed warning or log message that no related test watches.
//!
//! `warnings.warn("old", DeprecationWarning)` made `warnings.warn("new",
//! DeprecationWarning)` changes what the warning says and nothing the function
//! returns or stores. An exact assertion on the result passes on both versions,
//! so it earns no credit. `caplog_text::is_message_only_log_call_edit` says so
//! for a logging call on one line; this module reads the statement in the
//! source, so a call over several lines, a warning, and a local that only such
//! calls read (`message = "..."`) are seen too.
//!
//! The answer only withholds. It is `false` when the statement holds a call
//! that may do something else, when the old line was something else, and when a
//! related test may see the message in any way ([`watches_messages`]).

use super::admission::nested_blocks;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::raised_local::{Words, inert_names, plain_assignment, text_of};
use super::related_tests::PythonRelatedCandidate;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use super::{PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

/// Whether the edit of `line` only changes what a warning or a log record says,
/// adds one, or replaces one.
pub(super) fn only_emits_a_message(source: &str, line: usize, old_line: Option<&str>) -> bool {
    if !source.contains("warn") && !source.contains("log") {
        return false;
    }
    if !emits_at(source, line) {
        return false;
    }
    let Some(old) = old_line.filter(|old| !old.trim().is_empty()) else {
        return true;
    };
    if old.trim_start().starts_with('#') {
        return true;
    }
    // The old line in its place, else on its own: a call that was written on
    // one line, or one argument of a call written over several.
    let mut lines: Vec<&str> = source.split('\n').collect();
    let Some(place) = line.checked_sub(1).and_then(|at| lines.get_mut(at)) else {
        return false;
    };
    *place = old;
    let before = lines.join("\n");
    if parse_module_result(Path::new("<old-message>"), &before).is_ok() {
        return emits_at(&before, line);
    }
    let part = old.trim().trim_end_matches(',');
    let alone = format!("import warnings\ndef f():\n    {part}\n");
    if parse_module_result(Path::new("<old-call>"), &alone).is_ok() {
        return emits_at(&alone, 3) || is_text(part);
    }
    false
}

/// A string literal on its own, as an argument of a longer call.
fn is_text(part: &str) -> bool {
    use rustpython_parser::Parse;
    matches!(
        Expr::parse(part, "<old-part>"),
        Ok(Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(_),
            ..
        }))
    )
}

/// Whether the statement on `line` is a message call, or gives a local a value
/// that nothing but message calls read.
fn emits_at(source: &str, line: usize) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<message-call>"), source) else {
        return false;
    };
    let text = SourceText::new(source);
    let holds = |stmt: &Stmt| {
        (line_for_range_start(&text, stmt.range())..=line_for_range_end(&text, stmt.range()))
            .contains(&line)
    };
    let mut functions: Vec<Stmt> = Vec::new();
    let mut found: Option<Stmt> = None;
    // `); return n` on the changed line is code of its own.
    let mut on_line = 0usize;
    let mut warns = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        on_line += usize::from(holds(stmt) && nested_blocks(stmt).is_empty());
    });
    if on_line != 1 {
        return false;
    }
    visit_statements(&module.body, &mut |stmt| match stmt {
        Stmt::Import(import) => warns.extend(
            import
                .names
                .iter()
                .filter(|alias| alias.name.as_str() == "warnings")
                .map(|alias| {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    format!("{bound}.warn")
                }),
        ),
        Stmt::ImportFrom(import)
            if import
                .module
                .as_ref()
                .is_some_and(|module| module.as_str() == "warnings") =>
        {
            warns.extend(
                import
                    .names
                    .iter()
                    .filter(|alias| alias.name.as_str() == "warn")
                    .map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).to_string()),
            );
        }
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) if holds(stmt) => {
            functions.push(stmt.clone());
        }
        Stmt::Expr(_) | Stmt::Assign(_) | Stmt::AnnAssign(_) if holds(stmt) => {
            found = Some(stmt.clone());
        }
        _ => {}
    });
    let (Some(function), Some(changed)) = (functions.last().cloned(), found) else {
        return false;
    };
    warns.retain(|callee| {
        let root = callee.split('.').next().unwrap_or(callee);
        !functions.iter().any(|function| binds(function, root))
    });
    if message_names(&changed, &warns).is_some() {
        return true;
    }
    let Some((name, value)) = plain_assignment(&changed) else {
        return false;
    };
    if inert_names(value).is_none() {
        return false;
    }
    let Some(words) = Words::of(text_of(source, &function), name) else {
        return false;
    };
    if words.escapes || words.dynamic {
        return false;
    }
    let body = match &function {
        Stmt::FunctionDef(def) => &def.body,
        Stmt::AsyncFunctionDef(def) => &def.body,
        _ => return false,
    };
    // Every place that names the local gives it a value or puts it in a message.
    let (mut given, mut said) = (0, 0);
    visit_statements(body, &mut |stmt| {
        if let Some(names) = message_names(stmt, &warns) {
            said += names.iter().filter(|read| **read == name).count();
        } else if let Some((target, value)) = plain_assignment(stmt)
            && target == name
            && inert_names(value).is_some_and(|names| !names.contains(&name))
        {
            given += 1;
        }
    });
    said > 0 && given + said == words.mentions
}

/// Whether `function` gives `name` a value of its own, as a parameter or in its
/// body. An import is not counted: it is what makes the name a warning call.
fn binds(function: &Stmt, name: &str) -> bool {
    let (arguments, body) = match function {
        Stmt::FunctionDef(def) => (&def.args, &def.body),
        Stmt::AsyncFunctionDef(def) => (&def.args, &def.body),
        _ => return true,
    };
    let mut bound = arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .map(|argument| &argument.def)
        .chain(arguments.vararg.as_deref())
        .chain(arguments.kwarg.as_deref())
        .any(|argument| argument.arg.as_str() == name);
    visit_exprs_in_statements(body, &mut |expr| {
        bound |= matches!(expr, Expr::Name(given)
            if given.id.as_str() == name && given.ctx != ExprContext::Load);
    });
    bound
}

/// The names a warning or logging call reads; `None` for any other statement.
fn message_names<'a>(stmt: &'a Stmt, warns: &[String]) -> Option<Vec<&'a str>> {
    let Stmt::Expr(statement) = stmt else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let callee = expr_full_name(&call.func)?;
    if !warns.contains(&callee) && !logs(&callee) {
        return None;
    }
    let mut names = Vec::new();
    for argument in call
        .args
        .iter()
        .chain(call.keywords.iter().map(|keyword| &keyword.value))
    {
        names.extend(inert_names(argument)?);
    }
    Some(names)
}

/// A logging method on a logger by name (`logging`, `log`, `self._logger`,
/// `audit_log`): `parser.error` may raise, and `catalog.error` is no logger.
fn logs(callee: &str) -> bool {
    callee.rsplit_once('.').is_some_and(|(receiver, method)| {
        matches!(
            method,
            "debug"
                | "info"
                | "warning"
                | "warn"
                | "error"
                | "critical"
                | "fatal"
                | "exception"
                | "log"
        ) && receiver.rsplit('.').next().is_some_and(|last| {
            last.to_ascii_lowercase()
                .split('_')
                .any(|word| matches!(word, "log" | "logger" | "logging"))
        })
    })
}

/// Words of a test that may see a warning or a log record.
const WATCHERS: [&str; 14] = [
    "warn", "deprecat", "log", "caplog", "capsys", "capfd", "captur", "stdout", "stderr", "output",
    "handler", "mock", "patch", "record",
];

/// Whether the test, its decorators or its fixtures may look at a message.
pub(super) fn watches_messages(candidate: &PythonRelatedCandidate<'_>) -> bool {
    let test = candidate.test;
    if test.file_watches_messages || test.warning_may_fail {
        return true;
    }
    std::iter::once(&test.body_text)
        .chain(&test.decorators)
        .chain(&test.fixtures)
        .any(|text| {
            let text = text.to_ascii_lowercase();
            WATCHERS.iter().any(|word| text.contains(word))
        })
}

/// Words of code outside the tests that sees warnings or log records.
const FILE_WATCHERS: [&str; 15] = [
    "catch_warnings",
    "filterwarnings",
    "simplefilter",
    "showwarning",
    "recwarn",
    "warns(",
    "assertlogs",
    "caplog",
    "capsys",
    "capfd",
    "addhandler",
    "handlers",
    "loggerclass",
    "redirect_std",
    "sys.std",
];

/// Marks the tests whose file has code outside its tests that may look at a
/// message: a `setUp` that adds a handler, a helper that records warnings, a
/// `pytestmark` that turns one into an error, an autouse fixture.
pub(super) fn mark_watching_files(tests: &mut [PythonTest], sources: &HashMap<PathBuf, String>) {
    let mut bodies: BTreeMap<&Path, Vec<RangeInclusive<usize>>> = BTreeMap::new();
    for test in tests.iter() {
        let last = test.line + test.body_text.lines().count().max(1) - 1;
        let lines = test.line..=last;
        bodies.entry(&test.file).or_default().push(lines);
    }
    let watching: BTreeSet<PathBuf> = bodies
        .iter()
        .filter(|(file, bodies)| {
            sources.get(**file).is_some_and(|source| {
                source.lines().enumerate().any(|(index, line)| {
                    let line = line.to_ascii_lowercase();
                    let has = |word: &str| line.contains(word);
                    if line.trim_start().starts_with('#') {
                        return false;
                    }
                    renames_a_watcher(&line)
                        || (FILE_WATCHERS.iter().any(|word| has(word))
                            || (has("patch") || has("setattr") || has("mock"))
                                && (has("log") || has("warn")))
                            && !bodies.iter().any(|body| body.contains(&(index + 1)))
                })
            })
        })
        .map(|(file, _)| file.to_path_buf())
        .collect();
    for test in tests {
        test.file_watches_messages = watching.contains(&test.file);
    }
}

/// `from pytest import warns as expect`: the tests then name no watcher.
fn renames_a_watcher(line: &str) -> bool {
    let watches = |name: &str| WATCHERS.iter().any(|word| name.contains(word));
    let line = line.trim_start();
    if ["with ", "async ", "except"]
        .iter()
        .any(|start| line.starts_with(start))
    {
        return false;
    }
    line.match_indices(" as ").any(|(at, joint)| {
        let given = line[..at].split_whitespace().next_back().unwrap_or("");
        let name = line[at + joint.len()..]
            .split([',', ')', ' '])
            .next()
            .unwrap_or("");
        watches(given) && !watches(name)
    })
}

#[cfg(test)]
mod tests;
