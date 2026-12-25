//! Changed lines that hold nothing but a TypeScript type (#21212).
//!
//! A type may be written over several lines, such as the key list of
//! `const defaults: Omit<Options, 'key' | 'onExecute'> = {`. The compiler
//! erases it, so an edit of a line inside it changes no behavior and no test
//! can notice it. `annotation_only.rs` compares two versions of one line and
//! cannot place such a line; this module reads both versions of the file.

use super::comment_whitespace_only::reconstruct_old_source;
use super::parse::parse_on_worker;
use super::source_type_for;
use crate::analysis::diff::ChangedLine;
use oxc_ast::ast::{
    Decorator, TSAsExpression, TSInterfaceDeclaration, TSSatisfiesExpression,
    TSTypeAliasDeclaration, TSTypeAnnotation, TSTypeParameterDeclaration,
    TSTypeParameterInstantiation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::BTreeSet;
use std::path::Path;

/// The lines of a changed file, before and after the change, that hold only a
/// type.
pub(super) struct TypeOnlyLines {
    new: BTreeSet<usize>,
    old: BTreeSet<usize>,
}

impl TypeOnlyLines {
    /// `None` when either version cannot be read; every line then stays
    /// probed.
    pub(super) fn read(
        file: &Path,
        new_source: &str,
        added: &[ChangedLine],
        removed: &[ChangedLine],
    ) -> Option<Self> {
        let old_source = reconstruct_old_source(new_source, added, removed)?;
        let new = type_only_lines(file, new_source)?;
        if new.is_empty() {
            return None;
        }
        let old = type_only_lines(file, &old_source)?;
        Some(Self { new, old })
    }

    /// Whether the edit of `old_line` into `new_line` only rewrote a type.
    pub(super) fn only_a_type_changed(&self, old_line: usize, new_line: usize) -> bool {
        self.new.contains(&new_line) && self.old.contains(&old_line)
    }
}

/// The 1-based lines whose whole text belongs to one erased type. `None` when
/// the file does not parse, or holds a decorator: decorator metadata can make
/// a type a runtime value.
fn type_only_lines(file: &Path, source: &str) -> Option<BTreeSet<usize>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut types = ErasedTypes::default();
        types.visit_program(&parsed.program);
        if types.decorated {
            return None;
        }
        types.spans.sort_unstable_by_key(|span| span.start);
        let mut lines = BTreeSet::new();
        let mut at = 0;
        for (index, line) in source.split_inclusive('\n').enumerate() {
            let start = at + line.len() - line.trim_start().len();
            let end = at + line.trim_end().len();
            at += line.len();
            // The spans are disjoint, so only the last one that starts at or
            // before the line can hold it.
            let next = types
                .spans
                .partition_point(|span| span.start as usize <= start);
            let holds = next
                .checked_sub(1)
                .and_then(|span| types.spans.get(span))
                .is_some_and(|span| end <= span.end as usize);
            if start < end && holds {
                lines.insert(index + 1);
            }
        }
        Some(lines)
    })
    .ok()
    .flatten()
}

/// The outermost erased types; nothing inside one has to be visited.
#[derive(Default)]
struct ErasedTypes {
    spans: Vec<Span>,
    decorated: bool,
}

impl<'a> Visit<'a> for ErasedTypes {
    fn visit_decorator(&mut self, _: &Decorator<'a>) {
        self.decorated = true;
    }

    fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_type_parameter_instantiation(&mut self, it: &TSTypeParameterInstantiation<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        self.spans.push(it.type_annotation.span());
        walk::walk_expression(self, &it.expression);
    }

    fn visit_ts_satisfies_expression(&mut self, it: &TSSatisfiesExpression<'a>) {
        self.spans.push(it.type_annotation.span());
        walk::walk_expression(self, &it.expression);
    }
}

#[cfg(test)]
mod tests;
