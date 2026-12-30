//! The lines of a module's `__all__` that only list more names (#20256).
//!
//! `"percentage",` in `__all__` decides what `from module import *` binds. An
//! edit that only adds names there changes nothing a behavior test of the
//! module observes, and the function it names carries its own findings, so
//! the entry is read like a docstring line rather than as a finding.
//!
//! The reading fails closed. Every `__all__` binding on both sides must be a
//! top-level literal list or tuple of strings (or a `+=` of one) on lines of
//! its own, no old name may be missing from the new list, an annotation must
//! stay as it was, and the file may not mention `__all__` anywhere else,
//! because code that reads the list can act on a new entry. One reader is
//! allowed: a module-level `def __dir__(): return __all__`, which only lists
//! the names again for `dir()` (#21212). A file that gains
//! its first `__all__` keeps its finding unless the file itself is new: the
//! list can hide names that a star import used to bind.
//!
//! `__lazy_modules__` is read beside it (#21499): the list PEP 810 reads to load
//! the named modules lazily says as little about behavior as the import lines
//! it speaks of.

use super::reexports::literal_export_statements;
use super::related_tests::is_python_identifier_char;
use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged, Stmt};
use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::path::Path;

const LAZY_MODULES: &str = "__lazy_modules__";

/// One side's `__all__`: the lines and annotations of its statements and the
/// names it lists once they have all run.
#[derive(Default)]
struct ExportList {
    lines: Vec<RangeInclusive<usize>>,
    annotations: Vec<String>,
    names: HashSet<String>,
}

/// The `__all__` lines of the new and the old source, or none when the edit
/// may do more than list new names, and the lines of `__lazy_modules__`.
pub(super) fn quiet_export_lines(
    file: &Path,
    new_source: Option<&str>,
    old_source: Option<&str>,
) -> (Vec<RangeInclusive<usize>>, Vec<RangeInclusive<usize>>) {
    let read = || {
        let new_source = new_source.filter(|source| source.contains("__all__"))?;
        let new = export_list(file, new_source)?;
        let old_source = old_source?;
        let old = if old_source.trim().is_empty() {
            ExportList::default()
        } else {
            export_list(file, old_source)?
        };
        // An annotation runs at import, so an edit to one is not quiet.
        let same_annotations = old.lines.is_empty() || old.annotations == new.annotations;
        (same_annotations && old.names.is_subset(&new.names)).then_some((new.lines, old.lines))
    };
    let (mut new_lines, mut old_lines) = read().unwrap_or_default();
    new_lines.extend(new_source.and_then(|source| lazy_modules_list(file, source)));
    old_lines.extend(old_source.and_then(|source| lazy_modules_list(file, source)));
    (new_lines, old_lines)
}

/// The lines of the one top-level `__lazy_modules__ = [..]` of a source, when it
/// lists plain strings and nothing else in the file names it.
fn lazy_modules_list(file: &Path, source: &str) -> Option<RangeInclusive<usize>> {
    if mentions(source, LAZY_MODULES) != 1 {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    let text = SourceText::new(source);
    let (list, lines) = module.body.iter().find_map(|statement| {
        let (target, value) = match statement {
            // `__lazy_modules__ = LIMIT = [..]` gives other code the list too.
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.value.as_ref()),
                _ => return None,
            },
            Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
            _ => return None,
        };
        let named = matches!(target, Expr::Name(name) if name.id.as_str() == LAZY_MODULES);
        named.then(|| (value, lines_of(&text, statement.range())))
    })?;
    let items = match list {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::Set(set) => &set.elts,
        _ => return None,
    };
    let plain = items.iter().all(|item| {
        matches!(item, Expr::Constant(constant) if matches!(constant.value, Constant::Str(_)))
    });
    let alone = module
        .body
        .iter()
        .filter(|other| overlap(&lines_of(&text, other.range()), &lines))
        .count()
        == 1;
    (plain && alone).then_some(lines)
}

fn lines_of(
    text: &SourceText<'_>,
    range: rustpython_parser::text_size::TextRange,
) -> RangeInclusive<usize> {
    text.line_for_offset(usize::from(range.start()))
        ..=text.line_for_offset(usize::from(range.end()))
}

fn overlap(left: &RangeInclusive<usize>, right: &RangeInclusive<usize>) -> bool {
    left.start() <= right.end() && right.start() <= left.end()
}

fn export_list(file: &Path, source: &str) -> Option<ExportList> {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    let (statements, names) = literal_export_statements(&module.body)?;
    if mentions(source, "__all__") != statements.len() + dir_listings(&module.body) {
        return None;
    }
    let text = SourceText::new(source);
    let mut list = ExportList {
        lines: Vec::new(),
        annotations: Vec::new(),
        names: names.into_iter().collect(),
    };
    for statement in statements {
        let lines = lines_of(&text, statement.range());
        let shares_a_line = module.body.iter().any(|other| {
            other.range() != statement.range() && overlap(&lines_of(&text, other.range()), &lines)
        });
        if shares_a_line {
            return None;
        }
        if let Stmt::AnnAssign(assign) = statement {
            let range = assign.annotation.range();
            let annotation = source.get(range.start().into()..range.end().into())?;
            list.annotations.push(annotation.to_string());
        }
        list.lines.push(lines);
    }
    Some(list)
}

/// How many module-level `__dir__` functions do nothing but return `__all__`.
fn dir_listings(body: &[Stmt]) -> usize {
    body.iter()
        .filter(|statement| {
            matches!(statement, Stmt::FunctionDef(f)
                if f.name.as_str() == "__dir__"
                    && f.decorator_list.is_empty()
                    && matches!(f.body.as_slice(), [Stmt::Return(returned)]
                        if matches!(returned.value.as_deref(), Some(Expr::Name(name))
                            if name.id.as_str() == "__all__")))
        })
        .count()
}

/// How often the source names `word`, comments and strings included.
fn mentions(source: &str, word: &str) -> usize {
    source
        .match_indices(word)
        .filter(|(start, word)| {
            !source[..*start].ends_with(is_python_identifier_char)
                && !source[start + word.len()..].starts_with(is_python_identifier_char)
        })
        .count()
}
