//! Changed lines that differ only in erased TypeScript type syntax, judged on
//! the whole file (#20445).
//!
//! [`super::annotation_only`] parses one changed line at a time, so a line of
//! a wrapped signature (`  version: 0x30 | 0x50,`) is no statement and kept
//! its probe, which could then read `exposed`. This check parses the old and
//! the new file instead, drops the spans TypeScript erases, and compares what
//! is left of each changed block. Equal remains mean the emitted JavaScript
//! is the same, so no line of the block has behavior for a test to notice.
//!
//! Erased spans are type annotations (parameters, returns, variables, class
//! properties), the `?` of an optional parameter, type parameter
//! declarations, and `as`, `satisfies` and `!` on an expression. Type
//! arguments of a call stay: compiler plugins turn them into runtime values.
//!
//! The check fails closed: a JavaScript file, a file with a decorator on
//! either side (`emitDecoratorMetadata` emits parameter types), a side that
//! does not parse, a diff that does not line up with the source, and any
//! difference in the remaining text keep every probe.

use super::*;
use crate::analysis::diff::reconstruct_old_lines_with_origins;
use oxc_ast::ast::{
    ArrowFunctionExpression, Decorator, FormalParameter, Function, TSAsExpression,
    TSNonNullExpression, TSSatisfiesExpression, TSTypeAnnotation, TSTypeParameterDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, BTreeSet};

/// Changed lines that hold no runtime change.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ErasedTypeLines {
    /// New-side line numbers.
    pub(crate) added: BTreeSet<usize>,
    /// Old-side line numbers.
    pub(crate) removed: BTreeSet<usize>,
}

pub(crate) fn erased_type_lines(changed: &ChangedFile, new_source: &str) -> ErasedTypeLines {
    read_erased_type_lines(changed, new_source).unwrap_or_default()
}

fn read_erased_type_lines(changed: &ChangedFile, new_source: &str) -> Option<ErasedTypeLines> {
    let typescript = matches!(
        changed.path.extension().and_then(|ext| ext.to_str()),
        Some("ts" | "tsx" | "mts" | "cts")
    );
    if !typescript || (changed.added_lines.is_empty() && changed.removed_lines.is_empty()) {
        return None;
    }
    let old_lines = reconstruct_old_lines_with_origins(new_source, changed)?;
    let old_source = old_lines
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let new = RuntimeText::read(&changed.path, new_source)?;
    let old = RuntimeText::read(&changed.path, &old_source)?;
    let origins: Vec<Option<usize>> = old_lines.iter().map(|(origin, _)| *origin).collect();
    let mut out = ErasedTypeLines::default();
    for (removed, added) in changed_blocks(&origins, new_source.lines().count()) {
        if same_runtime_text(&old, &removed, &new, &added) {
            out.removed.extend(removed);
            out.added.extend(added);
        }
    }
    Some(out)
}

/// The changed blocks of the file as `(old-side lines, new-side lines)`: every
/// maximal run of changed lines between two unchanged ones.
fn changed_blocks(
    origins: &[Option<usize>],
    new_line_count: usize,
) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let mut blocks = Vec::new();
    let (mut old_start, mut new_start) = (1usize, 1usize);
    let ends = origins
        .iter()
        .enumerate()
        .filter_map(|(index, origin)| origin.map(|new_line| (index + 1, new_line)))
        .chain([(origins.len() + 1, new_line_count + 1)]);
    for (old_line, new_line) in ends {
        if old_start < old_line || new_start < new_line {
            blocks.push((old_start..old_line, new_start..new_line));
        }
        (old_start, new_start) = (old_line + 1, new_line + 1);
    }
    blocks
}

fn same_runtime_text(
    old: &RuntimeText,
    removed: &std::ops::Range<usize>,
    new: &RuntimeText,
    added: &std::ops::Range<usize>,
) -> bool {
    // A block without type syntax belongs to the other guards.
    if !old.holds_types(removed) && !new.holds_types(added) {
        return false;
    }
    if old.code_lines(removed) == new.code_lines(added) {
        return true;
    }
    // A longer type makes a formatter wrap the signature it sits in. Line
    // breaks between the tokens of a signature change nothing.
    old.in_signature(removed)
        && new.in_signature(added)
        && match (old.signature_text(removed), new.signature_text(added)) {
            (Some(old), Some(new)) => old == new,
            _ => false,
        }
}

/// One side of the file, with the type syntax dropped.
struct RuntimeText {
    lines: Vec<String>,
    /// What is left of each line that held type syntax.
    without_types: BTreeMap<usize, String>,
    /// First and last line of each function signature, up to its body.
    signatures: Vec<(usize, usize)>,
}

impl RuntimeText {
    /// `None` when the file does not parse or carries a decorator.
    fn read(file: &Path, source: &str) -> Option<Self> {
        let (mut types, signatures) = parse_on_worker(file, source, |file, source, allocator| {
            let ret = Parser::new(allocator, source, source_type_for(file)).parse();
            if !ret.errors.is_empty() || ret.panicked {
                return None;
            }
            let mut spans = TypeSpans {
                source,
                types: Vec::new(),
                signatures: Vec::new(),
                has_decorator: false,
            };
            spans.visit_program(&ret.program);
            (!spans.has_decorator).then_some((spans.types, spans.signatures))
        })
        .ok()
        .flatten()?;
        types.sort_unstable();
        let mut line_starts = vec![0usize];
        line_starts.extend(source.match_indices('\n').map(|(index, _)| index + 1));
        let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
        let lines: Vec<String> = source.lines().map(str::to_string).collect();
        let mut kept: BTreeMap<usize, (String, usize)> = BTreeMap::new();
        for (start, end) in types {
            for number in line_of(start)..=line_of(end.saturating_sub(1).max(start)) {
                let line_start = line_starts[number - 1];
                let line = lines.get(number - 1)?;
                let from = start.saturating_sub(line_start).min(line.len());
                let to = end.saturating_sub(line_start).min(line.len());
                let (text, read_to) = kept.entry(number).or_default();
                // Spans are sorted, so a nested one lies behind `read_to`.
                if from > *read_to {
                    text.push_str(line.get(*read_to..from)?);
                }
                *read_to = to.max(*read_to);
            }
        }
        let mut without_types = BTreeMap::new();
        for (number, (mut text, read_to)) in kept {
            let rest = lines.get(number - 1)?.get(read_to..)?;
            text.push_str(rest);
            // The space before a type that ended the line goes with it.
            if rest.is_empty() {
                text.truncate(text.trim_end().len());
            }
            without_types.insert(number, text);
        }
        Some(Self {
            without_types,
            signatures: signatures
                .into_iter()
                .map(|(start, end)| (line_of(start), line_of(end)))
                .collect(),
            lines,
        })
    }

    fn holds_types(&self, block: &std::ops::Range<usize>) -> bool {
        self.without_types.range(block.clone()).next().is_some()
    }

    fn line(&self, number: usize) -> &str {
        self.without_types
            .get(&number)
            .or_else(|| self.lines.get(number.saturating_sub(1)))
            .map_or("", String::as_str)
    }

    /// The block's text, leaving out lines that held nothing but type syntax.
    /// Other lines keep their exact text: they can be template content.
    fn code_lines(&self, block: &std::ops::Range<usize>) -> Vec<&str> {
        block
            .clone()
            .filter(|number| {
                self.without_types
                    .get(number)
                    .is_none_or(|text| !text.trim().is_empty())
            })
            .map(|number| self.line(number))
            .collect()
    }

    fn in_signature(&self, block: &std::ops::Range<usize>) -> bool {
        block.is_empty()
            || self
                .signatures
                .iter()
                .any(|(first, last)| *first <= block.start && block.end <= last + 1)
    }

    /// The block as one line, without the spaces and the trailing comma a
    /// formatter moves. `None` when a string, a comment or a regular
    /// expression could make a space count.
    fn signature_text(&self, block: &std::ops::Range<usize>) -> Option<String> {
        let joined = block
            .clone()
            .map(|number| self.line(number).trim())
            .collect::<Vec<_>>()
            .join(" ");
        if joined.contains(['"', '\'', '`', '/']) {
            return None;
        }
        let mut out = String::with_capacity(joined.len());
        let bracket_or_comma = |ch: char| "()[]{},".contains(ch);
        for ch in joined.chars() {
            if ch.is_whitespace() {
                if out
                    .chars()
                    .next_back()
                    .is_some_and(|last| !last.is_whitespace() && !bracket_or_comma(last))
                {
                    out.push(' ');
                }
                continue;
            }
            if bracket_or_comma(ch) && out.ends_with(' ') {
                out.pop();
            }
            if ch == ')' && out.ends_with(',') {
                out.pop();
            }
            out.push(ch);
        }
        Some(out.trim_end().to_string())
    }
}

struct TypeSpans<'s> {
    source: &'s str,
    types: Vec<(usize, usize)>,
    signatures: Vec<(usize, usize)>,
    has_decorator: bool,
}

impl TypeSpans<'_> {
    fn erase(&mut self, start: u32, end: u32) {
        if start < end {
            self.types.push((start as usize, end as usize));
        }
    }
}

impl<'a> Visit<'a> for TypeSpans<'_> {
    fn visit_decorator(&mut self, _: &Decorator<'a>) {
        self.has_decorator = true;
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &it.body {
            self.signatures
                .push((it.span.start as usize, body.span.start as usize));
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.signatures
            .push((it.span.start as usize, it.body.span.start as usize));
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if it.optional {
            let end = it
                .type_annotation
                .as_ref()
                .map_or(it.span.end, |annotation| annotation.span.end);
            self.erase(it.pattern.span().end, end);
        }
        walk::walk_formal_parameter(self, it);
    }

    fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
        // The colon belongs to the annotation, with the space before it.
        let before = self
            .source
            .get(..it.span.start as usize)
            .unwrap_or_default()
            .trim_end();
        let at_colon = self
            .source
            .get(it.span.start as usize..)
            .is_some_and(|text| text.starts_with(':'));
        let start = match (at_colon, before.strip_suffix(':')) {
            (true, _) => before.len(),
            (false, Some(rest)) => rest.trim_end().len(),
            (false, None) => it.span.start as usize,
        };
        self.types.push((start, it.span.end as usize));
    }

    fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
        self.erase(it.span.start, it.span.end);
    }

    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        self.erase(it.expression.span().end, it.span.end);
        self.visit_expression(&it.expression);
    }

    fn visit_ts_satisfies_expression(&mut self, it: &TSSatisfiesExpression<'a>) {
        self.erase(it.expression.span().end, it.span.end);
        self.visit_expression(&it.expression);
    }

    fn visit_ts_non_null_expression(&mut self, it: &TSNonNullExpression<'a>) {
        self.erase(it.expression.span().end, it.span.end);
        self.visit_expression(&it.expression);
    }
}
