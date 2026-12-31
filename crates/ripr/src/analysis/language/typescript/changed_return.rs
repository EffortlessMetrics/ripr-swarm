//! The old and new returned expression of a changed line inside a multi-line
//! `return` statement (#12380).
//!
//! A continuation line (`    typeof input === "function";`) reads as a bare
//! expression when the changed line is parsed alone. The expression that
//! decides the returned value is the statement's argument: the whole argument
//! of a multi-line `return`, or the one property value of a returned object
//! literal that holds the changed line. Both versions of the owner are parsed
//! with the same wrapper and the same descent, and the pair is reported only
//! when nothing outside that expression differs, so a change to a key, a
//! neighbouring property or the `return` keyword's own line never hides
//! behind an evaluated expression. Any parse failure, ambiguity or
//! unsupported shape yields `None` and the caller keeps its existing verdict.

use super::*;
use oxc_ast::ast::{ObjectPropertyKind as Kind, PropertyKind};

/// Wrappers that let an owner's recorded source parse as a program: a
/// function or arrow declaration as-is, a class member inside a class body.
const WRAPPERS: [(&str, &str); 2] = [("", ""), ("class __ripr_owner__ { ", " }")];

/// The old and new text of the returned expression (or the returned object's
/// one property value) that holds the changed line `changed` (0-based index
/// into `owner_lines`), with every other byte of the owner identical.
pub(crate) fn changed_multiline_return_expressions(
    file: &Path,
    owner_lines: &[String],
    changed: usize,
    old_line: &str,
) -> Option<(String, String)> {
    if old_line.contains('\n') || changed >= owner_lines.len() {
        return None;
    }
    let new_source = owner_lines.join("\n");
    let mut old_lines = owner_lines.to_vec();
    *old_lines.get_mut(changed)? = old_line.to_string();
    let old_source = old_lines.join("\n");
    for (prefix, suffix) in WRAPPERS {
        let Some(new_span) = locate(file, &new_source, prefix, suffix, changed) else {
            continue;
        };
        let old_span = locate(file, &old_source, prefix, suffix, changed)?;
        let new_expression = new_source.get(new_span.0..new_span.1)?;
        let old_expression = old_source.get(old_span.0..old_span.1)?;
        // Everything outside the selected expression must be identical.
        if new_source.get(..new_span.0)? != old_source.get(..old_span.0)?
            || new_source.get(new_span.1..)? != old_source.get(old_span.1..)?
        {
            return None;
        }
        return Some((old_expression.to_string(), new_expression.to_string()));
    }
    None
}

/// Byte span, in `source` coordinates, of the expression the descent selects,
/// or `None` when the wrapped source does not parse or no return covers the
/// changed line.
fn locate(
    file: &Path,
    source: &str,
    prefix: &str,
    suffix: &str,
    changed: usize,
) -> Option<(usize, usize)> {
    let wrapped = format!("{prefix}{source}{suffix}");
    let prefix_len = prefix.len();
    let source_len = source.len();
    parse_on_worker(file, &wrapped, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        // The changed line's own bytes, found once: counting the line breaks
        // before every node made an 800-line `switch` quadratic (#11738).
        let first = match changed.checked_sub(1) {
            None => 0,
            Some(breaks) => text.match_indices('\n').nth(breaks)?.0 + 1,
        };
        let last = text[first..].find('\n').map_or(text.len(), |at| first + at);
        let covers = |span: oxc_span::Span| {
            span.start as usize <= last && (span.end as usize).saturating_sub(1) >= first
        };
        let mut finder = Finder {
            covers: &covers,
            found: None,
            refused: false,
        };
        oxc_ast_visit::Visit::visit_program(&mut finder, &parsed.program);
        if finder.refused {
            return None;
        }
        let span = finder.found?;
        let (start, end) = (
            (span.start as usize).checked_sub(prefix_len)?,
            (span.end as usize).checked_sub(prefix_len)?,
        );
        (start < end && end <= source_len).then_some((start, end))
    })
    .ok()
    .flatten()
}

/// The outermost `return <argument>` whose lines include the changed line,
/// reduced to the expression that holds the changed line.
struct Finder<'f> {
    covers: &'f dyn Fn(oxc_span::Span) -> bool,
    found: Option<oxc_span::Span>,
    refused: bool,
}

impl<'a> oxc_ast_visit::Visit<'a> for Finder<'_> {
    fn visit_return_statement(&mut self, it: &oxc_ast::ast::ReturnStatement<'a>) {
        if self.found.is_some() || self.refused {
            return;
        }
        if !(self.covers)(it.span) {
            oxc_ast_visit::walk::walk_return_statement(self, it);
            return;
        }
        let Some(argument) = &it.argument else {
            self.refused = true;
            return;
        };
        let mut expression = argument.get_inner_expression();
        // A returned object literal: only the one property value holding
        // the changed line is the changed expression.
        while let Expression::ObjectExpression(object) = expression {
            let mut holding = object.properties.iter().filter(|property| match property {
                Kind::ObjectProperty(property) => (self.covers)(property.span),
                Kind::SpreadProperty(spread) => (self.covers)(spread.span),
            });
            let (Some(first), None) = (holding.next(), holding.next()) else {
                break;
            };
            let Kind::ObjectProperty(property) = first else {
                self.refused = true;
                return;
            };
            if property.computed
                || property.method
                || property.shorthand
                || property.kind != PropertyKind::Init
            {
                self.refused = true;
                return;
            }
            expression = property.value.get_inner_expression();
        }
        self.found = Some(expression.span());
    }
}

#[cfg(test)]
mod tests;
