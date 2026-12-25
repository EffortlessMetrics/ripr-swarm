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

use super::reexports::literal_export_statements;
use super::related_tests::is_python_identifier_char;
use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::{Expr, Mod, Ranged, Stmt};
use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::path::Path;

/// One side's `__all__`: the lines and annotations of its statements and the
/// names it lists once they have all run.
#[derive(Default)]
struct ExportList {
    lines: Vec<RangeInclusive<usize>>,
    annotations: Vec<String>,
    names: HashSet<String>,
}

/// The `__all__` lines of the new and the old source, or nothing when the
/// edit may do more than list new names.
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
    read().unwrap_or_default()
}

fn export_list(file: &Path, source: &str) -> Option<ExportList> {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    let (statements, names) = literal_export_statements(&module.body)?;
    if mentions(source) != statements.len() + dir_listings(&module.body) {
        return None;
    }
    let text = SourceText::new(source);
    let lines_of = |range: rustpython_parser::text_size::TextRange| {
        text.line_for_offset(usize::from(range.start()))
            ..=text.line_for_offset(usize::from(range.end()))
    };
    let mut list = ExportList {
        lines: Vec::new(),
        annotations: Vec::new(),
        names: names.into_iter().collect(),
    };
    for statement in statements {
        let lines = lines_of(statement.range());
        let shares_a_line = module.body.iter().any(|other| {
            let other_lines = lines_of(other.range());
            other.range() != statement.range()
                && other_lines.start() <= lines.end()
                && lines.start() <= other_lines.end()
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

/// How often the source names `__all__`, comments and strings included.
fn mentions(source: &str) -> usize {
    source
        .match_indices("__all__")
        .filter(|(start, word)| {
            !source[..*start].ends_with(is_python_identifier_char)
                && !source[start + word.len()..].starts_with(is_python_identifier_char)
        })
        .count()
}
