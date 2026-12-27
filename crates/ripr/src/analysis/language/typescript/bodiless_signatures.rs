//! Lines of TypeScript signatures that have no body (#21212).
//!
//! An overload signature, an abstract member and a `declare` field are erased
//! when TypeScript compiles, so no test can notice a change to one:
//!
//! ```ts
//! export function pick(a: number): number;   // erased
//! export function pick(a: string): string;   // erased
//! export function pick(a: any) {             // runs
//!   return a;
//! }
//! ```
//!
//! The lines come from the syntax tree of the whole file, since a wrapped
//! overload looks like a wrapped implementation until its last line. The
//! reading fails closed: a file that does not parse, a JavaScript file, a
//! member with a decorator or a computed key, and a line that also holds
//! other code keep their findings.

use super::*;
use oxc_ast::ast::{MethodDefinition, PropertyDefinition, PropertyDefinitionType};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The added lines of `changed` that belong to a signature without a body and
/// replace nothing that ran.
pub(super) fn added_bodiless_lines(
    changed: &ChangedFile,
    counterparts: &std::collections::BTreeMap<usize, &crate::analysis::diff::ChangedLine>,
    new_source: &str,
) -> std::collections::BTreeSet<usize> {
    let ranges = bodiless_signature_lines(&changed.path, new_source);
    let inside = |ranges: &[(usize, usize)], line: usize| {
        ranges
            .iter()
            .any(|(start, end)| (*start..=*end).contains(&line))
    };
    let mut old_ranges = None;
    changed
        .added_lines
        .iter()
        .map(|added| added.line)
        .filter(|line| inside(&ranges, *line))
        .filter(|line| {
            // A removed line that ran keeps its record on the line that
            // replaced it: `return a;` turned into `f(a: string): void;` is
            // lost behavior. A removed signature or header line did not run.
            counterparts.get(line).is_none_or(|removed| {
                is_signature_opening_line(&changed.path, &removed.text)
                    || inside(
                        old_ranges.get_or_insert_with(|| {
                            comment_whitespace_only::reconstruct_old_source(
                                new_source,
                                &changed.added_lines,
                                &changed.removed_lines,
                            )
                            .map(|old| bodiless_signature_lines(&changed.path, &old))
                            .unwrap_or_default()
                        }),
                        removed.line,
                    )
            })
        })
        .collect()
}

/// 1-based inclusive line ranges of every signature without a body.
fn bodiless_signature_lines(file: &Path, source: &str) -> Vec<(usize, usize)> {
    let typescript = matches!(
        file.extension().and_then(|extension| extension.to_str()),
        Some("ts" | "tsx" | "mts" | "cts")
    );
    if !typescript {
        return Vec::new();
    }
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() || ret.panicked {
            return Vec::new();
        }
        let mut signatures = Signatures {
            source: SourceText::new(source),
            lines: Vec::new(),
        };
        signatures.visit_program(&ret.program);
        signatures.lines
    })
    .unwrap_or_default()
}

struct Signatures<'s> {
    source: SourceText<'s>,
    lines: Vec<(usize, usize)>,
}

impl Signatures<'_> {
    /// Record the lines of `span` when they hold nothing else.
    fn record(&mut self, span: oxc_span::Span) {
        let (start, end) = (span.start as usize, span.end as usize);
        let text = self.source.text();
        let (Some(before), Some(after)) = (text.get(..start), text.get(end..)) else {
            return;
        };
        let before = before.rsplit('\n').next().unwrap_or_default().trim();
        let after = after.split('\n').next().unwrap_or_default().trim();
        let after = after.strip_prefix(';').unwrap_or(after).trim_start();
        if matches!(before, "" | "export" | "export default")
            && (after.is_empty() || after.starts_with("//"))
        {
            self.lines.push((
                self.source.line_for_offset(start),
                self.source.line_for_offset(end),
            ));
        }
    }
}

impl<'a> Visit<'a> for Signatures<'_> {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        // A method's own signature is read with its modifiers and key below.
        if it.body.is_none() && it.id.is_some() {
            self.record(it.span);
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        if it.value.body.is_none() && it.decorators.is_empty() && !it.computed {
            self.record(it.span);
        }
        walk::walk_method_definition(self, it);
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        let erased =
            it.declare || it.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition;
        if erased && it.value.is_none() && it.decorators.is_empty() && !it.computed {
            self.record(it.span);
        }
        walk::walk_property_definition(self, it);
    }
}

#[cfg(test)]
mod tests;
