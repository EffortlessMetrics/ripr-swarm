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
use crate::analysis::diff::{ChangedFile, ChangedLine};
use oxc_ast::ast::{
    Decorator, TSAsExpression, TSInterfaceDeclaration, TSSatisfiesExpression,
    TSTypeAliasDeclaration, TSTypeAnnotation, TSTypeParameterDeclaration,
    TSTypeParameterInstantiation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The lines of a changed file, before and after the change, that hold only a
/// type.
pub(super) struct TypeOnlyLines {
    new: Side,
    old: Side,
}

/// One version of the file.
struct Side {
    /// The 1-based lines whose whole text belongs to one erased type.
    type_only: BTreeSet<usize>,
    /// Each line's code: its text without types, comments, whitespace and a
    /// trailing `,` or `;`.
    code: Vec<String>,
    /// The first and last line of each top-level statement.
    statements: Vec<(usize, usize)>,
    /// Lines on which code changed and no finding says so.
    unrecorded: BTreeSet<usize>,
}

impl TypeOnlyLines {
    /// `None` when either version cannot be read; every line then stays
    /// probed. `counterparts` is the file's one pairing of added and removed
    /// lines. `is_probed` says whether an added line gets a finding, and
    /// `recorded_removals` holds the old-side lines that get one.
    pub(super) fn read(
        changed: &ChangedFile,
        new_source: &str,
        counterparts: &BTreeMap<usize, &ChangedLine>,
        is_probed: impl Fn(&ChangedLine) -> bool,
        recorded_removals: impl FnOnce() -> BTreeSet<usize>,
    ) -> Option<Self> {
        let old_source =
            reconstruct_old_source(new_source, &changed.added_lines, &changed.removed_lines)?;
        let new = Side::read(&changed.path, new_source)?;
        if new.type_only.is_empty() {
            return None;
        }
        let old = Side::read(&changed.path, &old_source)?;
        let mut lines = Self { new, old };
        lines.find_unrecorded(changed, counterparts, is_probed, &recorded_removals());
        Some(lines)
    }

    /// Whether the edit of `old_line` into `new_line` only rewrote a type.
    ///
    /// The type may close on a line that also held code, such as the default
    /// of `} = { k: 4 },`. When that code went away without a finding of its
    /// own, the finding of the type is the only trace of the change, so it
    /// stays.
    pub(super) fn only_a_type_changed(&self, old_line: usize, new_line: usize) -> bool {
        self.new.type_only.contains(&new_line)
            && self.old.type_only.contains(&old_line)
            && !self.new.has_unrecorded_change_near(new_line)
            && !self.old.has_unrecorded_change_near(old_line)
    }

    /// Drops from `erased` the lines of a statement in which other code changed
    /// without a finding of its own.
    pub(super) fn keep_lines_beside_unrecorded_code(
        &self,
        erased: &mut super::erased_type_lines::ErasedTypeLines,
    ) {
        erased
            .added
            .retain(|line| !self.new.has_unrecorded_change_near(*line));
        erased
            .removed
            .retain(|line| !self.old.has_unrecorded_change_near(*line));
    }

    fn find_unrecorded(
        &mut self,
        changed: &ChangedFile,
        counterparts: &BTreeMap<usize, &ChangedLine>,
        is_probed: impl Fn(&ChangedLine) -> bool,
        recorded_removals: &BTreeSet<usize>,
    ) {
        let mut any_recorded = false;
        // Old line, new line, and whether only brackets changed.
        let mut unrecorded: Vec<(Option<usize>, Option<usize>, bool)> = Vec::new();
        for added in &changed.added_lines {
            let old_line = counterparts.get(&added.line).map(|removed| removed.line);
            let before = old_line.map_or("", |line| self.old.code_at(line));
            let after = self.new.code_at(added.line);
            if before == after {
                continue;
            }
            if is_probed(added) {
                any_recorded = true;
            } else {
                let brackets = only_brackets(before) && only_brackets(after);
                unrecorded.push((old_line, Some(added.line), brackets));
            }
        }
        let paired: BTreeSet<usize> = counterparts.values().map(|removed| removed.line).collect();
        for removed in &changed.removed_lines {
            let before = self.old.code_at(removed.line);
            if paired.contains(&removed.line) || before.is_empty() {
                continue;
            }
            if recorded_removals.contains(&removed.line) {
                any_recorded = true;
            } else {
                unrecorded.push((Some(removed.line), None, only_brackets(before)));
            }
        }
        for (old_line, new_line, brackets) in unrecorded {
            // Brackets come and go with the code they hold, which has the
            // finding.
            if brackets && any_recorded {
                continue;
            }
            self.old.unrecorded.extend(old_line);
            self.new.unrecorded.extend(new_line);
        }
    }
}

fn only_brackets(code: &str) -> bool {
    code.chars()
        .all(|ch| matches!(ch, '{' | '}' | '(' | ')' | '[' | ']'))
}

impl Side {
    /// `None` when the file does not parse, or holds a decorator: decorator
    /// metadata can make a type a runtime value.
    fn read(file: &Path, source: &str) -> Option<Self> {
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
            let mut type_only = BTreeSet::new();
            let mut line_starts = Vec::new();
            let mut at = 0;
            for (index, line) in source.split_inclusive('\n').enumerate() {
                line_starts.push(at);
                let start = at + line.len() - line.trim_start().len();
                let end = at + line.trim_end().len();
                at += line.len();
                // The spans are disjoint, so only the last one that starts at
                // or before the line can hold it.
                let next = types
                    .spans
                    .partition_point(|span| span.start as usize <= start);
                let holds = next
                    .checked_sub(1)
                    .and_then(|span| types.spans.get(span))
                    .is_some_and(|span| end <= span.end as usize);
                if start < end && holds {
                    type_only.insert(index + 1);
                }
            }
            let line_of =
                |offset: u32| line_starts.partition_point(|start| *start <= offset as usize);
            let statements = parsed
                .program
                .body
                .iter()
                .map(|statement| {
                    let span = statement.span();
                    (line_of(span.start), line_of(span.end.saturating_sub(1)))
                })
                .collect();
            let mut erased = types.spans;
            erased.extend(parsed.program.comments.iter().map(|comment| comment.span));
            erased.sort_unstable_by_key(|span| span.start);
            Some(Self {
                type_only,
                code: code_by_line(source, &erased),
                statements,
                unrecorded: BTreeSet::new(),
            })
        })
        .ok()
        .flatten()
    }

    fn code_at(&self, line: usize) -> &str {
        line.checked_sub(1)
            .and_then(|index| self.code.get(index))
            .map_or("", String::as_str)
    }

    /// Whether code changed without a finding in the statement that holds
    /// `line`.
    fn has_unrecorded_change_near(&self, line: usize) -> bool {
        self.statements
            .iter()
            .filter(|(first, last)| (*first..=*last).contains(&line))
            .any(|(first, last)| self.unrecorded.range(*first..=*last).next().is_some())
    }
}

/// Each line of `source` without the `erased` spans (sorted by start),
/// whitespace and a trailing `,` or `;`.
fn code_by_line(source: &str, erased: &[Span]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut code = String::new();
    let mut spans = erased.iter().peekable();
    let mut erased_to = 0;
    for (at, ch) in source.char_indices() {
        while let Some(span) = spans.next_if(|span| span.start as usize <= at) {
            erased_to = erased_to.max(span.end as usize);
        }
        if ch == '\n' {
            lines.push(std::mem::take(&mut code));
        } else if at >= erased_to && !ch.is_whitespace() {
            code.push(ch);
        }
    }
    lines.push(code);
    for line in &mut lines {
        line.truncate(line.trim_end_matches([',', ';']).len());
    }
    lines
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
