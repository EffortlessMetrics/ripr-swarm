//! #20251: a private module-level name renamed throughout its file.
//!
//! `_not_finite` renamed to `_non_finite_text` at its `def` and at every call
//! runs the same code, so neither line has a behavior for a test to notice.
//! The rename counts only when all of this holds:
//!
//! - both names start with one underscore, so neither is public API;
//! - the name is bound once, by a paired top-level `def` without decorators
//!   or a plain `NAME = value`, and nothing else in the file binds it;
//! - the old name is gone from the new file, the new name was not in the old
//!   one, comments and strings included. No other Python file spells either
//!   name (`mod._new = stub` would start to work). No stub beside this one
//!   and no packaging file above it (`[project.scripts]`) spells the old one;
//! - the file itself uses the name. An unused private name is reached some
//!   other way, such as a registry that collects a `_check_` prefix;
//! - the name is never an attribute, a parameter, a keyword argument, part
//!   of an import or inside a string's text (`f"{_x=}"` prints it), where the
//!   spelling itself is read at run time. A renamed function is only ever
//!   called: passed as a value, its `__name__` travels with it;
//! - no annotation spells it under `from __future__ import annotations`,
//!   which keeps the annotation's text (`inspect.signature`);
//! - neither file has a star import, which may bind the new name;
//! - neither file reads names at run time (`globals()`, `eval`,
//!   `.__name__`, frame inspection, `getattr` with a computed name), or has
//!   a non-ASCII identifier, which Python may normalize to another spelling.
//!
//! Anything else stays probed. Not covered: a traceback or a log format that
//! prints the function's name (`%(funcName)s`), a notebook, and another file that builds the
//! private name from parts.

use super::super::private_rename::{around_name, rename_only_lines, spells, times_spelled};
use super::bounded_read::{CappedWorkspaceSources, read_source_capped};
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::source_facts::parse_module_result;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::python::rustpython_substrate::lexer::lex;
use crate::analysis::language::python::rustpython_substrate::{Mode, Parse, Tok};
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Names whose use lets a file read identifier spellings at run time.
const NAME_READERS: [&str; 25] = [
    "globals",
    "locals",
    "vars",
    "dir",
    "eval",
    "exec",
    "inspect",
    "_getframe",
    "currentframe",
    "__qualname__",
    "__getattr__",
    "co_name",
    "__dict__",
    "__annotations__",
    "get_type_hints",
    "modules",
    "attrgetter",
    "methodcaller",
    "import_module",
    "resolve_name",
    "__globals__",
    "__getattribute__",
    "f_globals",
    "f_locals",
    "tb_frame",
];

/// Calls that look an attribute up by the text of their second argument. A
/// literal second argument is checked as a string; anything else may spell
/// any name.
const ATTRIBUTE_READERS: [&str; 4] = ["getattr", "setattr", "hasattr", "delattr"];

/// Packaging files that can name a module's function as an entry point.
const PACKAGING_FILES: [&str; 2] = ["pyproject.toml", "setup.cfg"];
const MAX_PACKAGING_BYTES: u64 = 1 << 20;

/// Added lines of `changed` that only apply an established private rename.
pub(super) fn private_rename_lines(
    root: &Path,
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    workspace: &CappedWorkspaceSources,
    old_source: Option<&str>,
) -> BTreeSet<usize> {
    let (Some(new_source), Some(old_source)) = (
        workspace.sources.get(&changed.path).map(String::as_str),
        old_source,
    ) else {
        return BTreeSet::new();
    };
    rename_only_lines(
        &changed.added_lines,
        counterparts,
        declares,
        |from, to, old_line, new_line| {
            is_private(from)
                && is_private(to)
                && !spells(new_source, from)
                && !spells(old_source, to)
                // A file that was not read may still use the old name.
                && workspace.limits.is_empty()
                && workspace.io_failures.is_empty()
                && renamed_binding(&changed.path, old_source, from, old_line)
                    .zip(renamed_binding(&changed.path, new_source, to, new_line))
                    .is_some_and(|(old, new)| old == new)
                && workspace
                    .sources
                    .iter()
                    .all(|(path, source)| {
                        *path == changed.path || !(spells(source, from) || spells(source, to))
                    })
                && !named_beside_the_code(root, &changed.path, from)
        },
    )
}

/// Whether `line` can open a top-level binding of `name`; the syntax tree
/// decides. Most changed lines are uses and need no parse.
fn declares(line: &str, name: &str) -> bool {
    !line.starts_with(char::is_whitespace)
        && around_name(line, name).is_some_and(|(before, after)| match before {
            Some(word) => word == "def",
            None => {
                let after = after.trim_start();
                after.starts_with(':') || (after.starts_with('=') && !after.starts_with("=="))
            }
        })
}

/// Whether the stub of `file` or a packaging file in a directory above it
/// spells `name`, or cannot be read. A symlink is not followed: it may lead
/// to a pipe or a device that never ends.
fn named_beside_the_code(root: &Path, file: &Path, name: &str) -> bool {
    let packaging = file.ancestors().skip(1).flat_map(|directory| {
        PACKAGING_FILES
            .iter()
            .map(|packaging| directory.join(packaging))
    });
    std::iter::once(file.with_extension("pyi"))
        .chain(packaging)
        .any(|relative| {
            let path = root.join(relative);
            match std::fs::symlink_metadata(&path) {
                Ok(_) => read_source_capped(&path, MAX_PACKAGING_BYTES, None)
                    .map_or(true, |text| spells(&text, name)),
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            }
        })
}

fn is_private(name: &str) -> bool {
    name.starts_with('_') && !name.starts_with("__") && name.len() > 1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    Function,
    Value,
}

/// How `source` binds `name` at top level on `line`, when that is its only
/// binding and no use of it can observe the spelling.
fn renamed_binding(path: &Path, source: &str, name: &str, line: usize) -> Option<Binding> {
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return None;
    };
    let line_at = |offset: usize| source[..offset].matches('\n').count() + 1;
    let binding = module.body.iter().find_map(|statement| {
        let bound = match statement {
            Stmt::FunctionDef(def) => (def.name.as_str() == name && def.decorator_list.is_empty())
                .then_some(Binding::Function),
            Stmt::AsyncFunctionDef(def) => (def.name.as_str() == name
                && def.decorator_list.is_empty())
            .then_some(Binding::Function),
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Name(target)] if target.id.as_str() == name => Some(Binding::Value),
                _ => None,
            },
            Stmt::AnnAssign(assign) => match assign.target.as_ref() {
                Expr::Name(target) if target.id.as_str() == name && assign.value.is_some() => {
                    Some(Binding::Value)
                }
                _ => None,
            },
            _ => None,
        };
        bound.filter(|_| line_at(usize::from(statement.range().start())) == line)
    })?;
    if a_postponed_annotation_spells(&module.body, name) {
        return None;
    }
    let interpolated = interpolated_uses(&module.body, name, binding)?;
    uses_hide_the_spelling(source, name, binding, interpolated).then_some(binding)
}

/// Whether an annotation that Python keeps as text spells `name`.
fn a_postponed_annotation_spells(body: &[Stmt], name: &str) -> bool {
    let postponed = body.iter().any(|statement| {
        matches!(statement, Stmt::ImportFrom(import)
            if import.module.as_deref() == Some("__future__")
                && import.names.iter().any(|alias| alias.name.as_str() == "annotations"))
    });
    let mut spelled = false;
    let mut read = |annotation: Option<&Expr>| {
        if let Some(annotation) = annotation {
            walk_expr(annotation, &mut |expr| {
                spelled |= matches!(expr, Expr::Name(read) if read.id.as_str() == name);
            });
        }
    };
    if postponed {
        visit_statements(body, &mut |statement| {
            let (args, returns) = match statement {
                Stmt::FunctionDef(def) => (&def.args, &def.returns),
                Stmt::AsyncFunctionDef(def) => (&def.args, &def.returns),
                Stmt::AnnAssign(assign) => return read(Some(&assign.annotation)),
                _ => return,
            };
            read(returns.as_deref());
            let plain = args.posonlyargs.iter().chain(&args.args);
            for arg in plain.chain(&args.kwonlyargs) {
                read(arg.def.annotation.as_deref());
            }
            for arg in args.vararg.iter().chain(&args.kwarg) {
                read(arg.annotation.as_deref());
            }
        });
    }
    spelled
}

/// How often an f-string's `{..}` reads `name`, or `None` when an f-string
/// prints the spelling, passes a renamed function along as a value or reads
/// a non-ASCII identifier.
fn interpolated_uses(body: &[Stmt], name: &str, binding: Binding) -> Option<usize> {
    let mut printed = false;
    let mut reads = BTreeSet::new();
    let mut callees = BTreeSet::new();
    let mut joined_str = |outer: &Expr| {
        let Expr::JoinedStr(joined) = outer else {
            return;
        };
        for value in &joined.values {
            walk_expr(value, &mut |expr| match expr {
                Expr::Constant(constant) => {
                    // `f"x{_x=}"` is the one text `x_x=`: no word boundary.
                    printed |=
                        matches!(&constant.value, Constant::Str(text) if text.contains(name));
                }
                Expr::Name(read)
                    if !read
                        .id
                        .as_str()
                        .chars()
                        .all(crate::analysis::folds_to_itself) =>
                {
                    printed = true
                }
                Expr::Name(read) if read.id.as_str() == name => {
                    reads.insert(read.range.start());
                }
                Expr::Call(call) => {
                    callees.insert(call.func.range().start());
                }
                _ => {}
            });
        }
    };
    visit_exprs_in_statements(body, &mut joined_str);
    // Parameter annotations and `type` aliases are not statement headers that
    // `visit_exprs_in_statements` walks; read their f-strings here only.
    visit_statements(body, &mut |statement| {
        let args = match statement {
            Stmt::FunctionDef(def) => Some(&def.args),
            Stmt::AsyncFunctionDef(def) => Some(&def.args),
            _ => None,
        };
        if let Some(args) = args {
            let plain = args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs);
            for arg in plain {
                if let Some(annotation) = arg.def.annotation.as_deref() {
                    walk_expr(annotation, &mut joined_str);
                }
            }
        }
        if let Stmt::TypeAlias(alias) = statement {
            walk_expr(&alias.value, &mut joined_str);
        }
    });
    let hidden = !printed && (binding == Binding::Value || reads.is_subset(&callees));
    hidden.then_some(reads.len())
}

/// Lexer payloads keep escapes; decode a parsed ordinary literal's text.
fn decoded_string_payload(source: &str, range: std::ops::Range<usize>) -> Option<String> {
    let literal = source.get(range)?;
    let parsed = Expr::parse(literal, "<string-spelling>").ok()?;
    if let Expr::Constant(constant) = parsed
        && let Constant::Str(decoded) = constant.value
    {
        return Some(decoded);
    }
    None
}

/// Whether every token of `source` that spells `name` is its one binding or a
/// plain use of it, and the file reads no identifier spelling at run time.
/// An f-string is one token here, so the `interpolated` uses the syntax tree
/// found must account for every time its text spells the name.
fn uses_hide_the_spelling(source: &str, name: &str, binding: Binding, interpolated: usize) -> bool {
    let mut tokens = Vec::new();
    for token in lex(source, Mode::Module) {
        let Ok((token, range)) = token else {
            return false;
        };
        tokens.push((token, range.start().to_usize()..range.end().to_usize()));
    }
    let mut depth = 0usize;
    let mut bindings = 0usize;
    let mut used = interpolated > 0;
    let mut statement_start = 0usize;
    // `if FAST: from m import _x` is one logical line, so an import can start
    // after other tokens, and `from _x import y` spells the name before it.
    let mut importing = false;
    let mut spelled_in_statement = false;
    let mut spelled_in_f_strings = 0usize;
    // Bracket depth of the open `def` header and of each open lambda header:
    // a name that follows `(`, `,`, `*` or `lambda` there is a parameter.
    let mut def_header = None;
    let mut lambda_headers = Vec::new();
    // Adjacent strings are one string, so `'_' 'old'` or `'_' f'old'` spells
    // the name where neither part does. Substrings inside a longer joined word
    // (`'user_'` `'older'`) do not.
    let mut adjacent = String::new();
    let mut spelled_apart = 0usize;
    for (at, (token, token_range)) in tokens.iter().enumerate() {
        match token {
            Tok::String { value, kind, .. } => {
                let text = if !kind.is_any_fstring()
                    && !kind.is_any_bytes()
                    && value.contains('\\')
                    && !kind.is_raw()
                {
                    decoded_string_payload(source, token_range.clone())
                        .unwrap_or_else(|| value.to_owned())
                } else {
                    value.to_owned()
                };
                if !kind.is_any_fstring() && spells(&text, name) {
                    return false;
                }
                spelled_apart += times_spelled(&text, name);
                adjacent.push_str(&text);
                if times_spelled(&adjacent, name) > spelled_apart {
                    return false;
                }
            }
            _ => {
                adjacent.clear();
                spelled_apart = 0;
            }
        }
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.saturating_sub(1);
                def_header = def_header.filter(|header| *header <= depth);
            }
            Tok::Def => def_header = Some(depth + 1),
            Tok::Lambda => lambda_headers.push(depth),
            Tok::Colon if lambda_headers.last() == Some(&depth) => {
                lambda_headers.pop();
            }
            Tok::Newline | Tok::Semi | Tok::Indent | Tok::Dedent => {
                statement_start = at + 1;
                importing = false;
                spelled_in_statement = false;
            }
            // `from m import *` may bind the new name too.
            Tok::Import
                if spelled_in_statement
                    || matches!(tokens.get(at + 1).map(|(tok, _)| tok), Some(Tok::Star)) =>
            {
                return false;
            }
            Tok::Import => importing = true,
            Tok::String { value, kind, .. } if kind.is_any_fstring() => {
                let mut readers = NAME_READERS.iter().chain(&ATTRIBUTE_READERS);
                if readers.any(|reader| spells(value, reader)) || spells(value, "__name__") {
                    return false;
                }
                spelled_in_f_strings += times_spelled(value, name);
            }
            Tok::Name { name: found } => {
                let previous = at.checked_sub(1).map(|before| &tokens[before].0);
                let next = tokens.get(at + 1).map(|(tok, _)| tok);
                let member = matches!(previous, Some(Tok::Dot));
                if !found.chars().all(crate::analysis::folds_to_itself)
                    || NAME_READERS.contains(&found.as_str())
                    || (member && found == "__name__")
                {
                    return false;
                }
                if ATTRIBUTE_READERS.contains(&found.as_str())
                    && !reads_a_literal_attribute(&tokens[at + 1..])
                {
                    return false;
                }
                if found != name {
                    continue;
                }
                spelled_in_statement = true;
                let first = at == statement_start;
                let in_parameters =
                    def_header == Some(depth) || lambda_headers.last() == Some(&depth);
                let parameter = in_parameters
                    && matches!(
                        previous,
                        Some(Tok::Lpar | Tok::Comma | Tok::Lambda | Tok::Star | Tok::DoubleStar)
                    );
                if member
                    || importing
                    || parameter
                    || matches!(
                        previous,
                        Some(
                            Tok::Class
                                | Tok::For
                                | Tok::As
                                | Tok::Global
                                | Tok::Nonlocal
                                | Tok::Del
                        )
                    )
                    || matches!(next, Some(Tok::ColonEqual))
                {
                    return false;
                }
                let assigned = matches!(next, Some(Tok::Equal))
                    || (first && depth == 0 && matches!(next, Some(Tok::Colon)));
                // `f(_x=1)` names a parameter.
                if assigned && depth > 0 {
                    return false;
                }
                let defined = matches!(previous, Some(Tok::Def));
                if assigned || defined {
                    bindings += 1;
                } else if binding == Binding::Function && !matches!(next, Some(Tok::Lpar)) {
                    return false;
                } else {
                    used = true;
                }
            }
            _ => {}
        }
    }
    bindings == 1 && used && spelled_in_f_strings == interpolated
}

/// Whether the call whose arguments start `tokens` passes a plain string as
/// its second argument.
fn reads_a_literal_attribute(tokens: &[(Tok, std::ops::Range<usize>)]) -> bool {
    let Some((Tok::Lpar, _)) = tokens.first() else {
        return false;
    };
    let arguments = &tokens[1..];
    let mut depth = 0usize;
    for (at, (token, _)) in arguments.iter().enumerate() {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace if depth == 0 => return false,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth -= 1,
            Tok::Comma if depth == 0 => {
                return matches!(
                    arguments.get(at + 1..at + 3),
                    Some([(Tok::String { kind, .. }, _), (Tok::Comma | Tok::Rpar, _)])
                        if !kind.is_any_fstring()
                );
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests;
