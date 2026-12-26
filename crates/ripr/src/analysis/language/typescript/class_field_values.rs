//! Class fields an edit leaves with the same value (#20705).
//!
//! `limit: number = 20` changed to `limit: number | string = 20`, or to
//! `readonly limit: number = 20`, runs the same code: TypeScript erases the
//! annotation and the modifier. Such a line is no unread behavior, so it must
//! not make the run incomplete.
//!
//! Both versions of the file are parsed, and each field's value is compared
//! as text with its own type syntax and comments removed. Everything that
//! does not compare equal stays a changed value: a field whose name appears
//! twice, a decorated field (its annotation can become runtime metadata), a
//! line that holds more than the field, and a file whose old version cannot
//! be rebuilt or parsed.

use super::comment_whitespace_only::reconstruct_old_source;
use super::parse::parse_on_worker;
use super::source_type_for;
use crate::analysis::diff::ChangedFile;
use oxc_ast::ast::{
    Class, ClassElement, Expression, TSAsExpression, TSNonNullExpression, TSSatisfiesExpression,
    TSTypeAnnotation, TSTypeAssertion, TSTypeParameterDeclaration, TSTypeParameterInstantiation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::Path;

/// The owner-gap label of the fields this module compares.
pub(crate) const FIELD_INITIALIZER_SHAPE: &str = "class field initializer";

#[derive(Debug, PartialEq, Eq)]
struct FieldValue {
    class: String,
    key: String,
    is_static: bool,
    value: String,
    decorated: bool,
    /// 1-based lines, `None` when one of them holds something else too.
    lines: Option<RangeInclusive<usize>>,
}

impl FieldValue {
    fn is_the_field(&self, other: &Self) -> bool {
        (&self.class, &self.key, self.is_static) == (&other.class, &other.key, other.is_static)
    }
}

/// The lines of `source` that belong to a class field whose value the edit
/// did not change.
pub(crate) fn unchanged_field_lines(changed: &ChangedFile, source: &str) -> BTreeSet<usize> {
    let fields = reconstruct_old_source(source, &changed.added_lines, &changed.removed_lines)
        .and_then(|old| field_values(&changed.path, &old))
        .zip(field_values(&changed.path, source));
    let Some((old, new)) = fields else {
        return BTreeSet::new();
    };
    new.iter()
        .filter(|field| {
            let mut before = old.iter().filter(|other| field.is_the_field(other));
            !field.decorated
                && new.iter().filter(|other| field.is_the_field(other)).count() == 1
                && before
                    .next()
                    .is_some_and(|other| !other.decorated && other.value == field.value)
                && before.next().is_none()
        })
        .filter_map(|field| field.lines.clone())
        .flatten()
        .collect()
}

fn field_values(file: &Path, source: &str) -> Option<Vec<FieldValue>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut fields = Fields {
            source,
            comments: parsed.program.comments.iter().map(|it| it.span).collect(),
            found: Vec::new(),
        };
        fields.visit_program(&parsed.program);
        Some(fields.found)
    })
    .ok()
    .flatten()
}

struct Fields<'s> {
    source: &'s str,
    comments: Vec<Span>,
    found: Vec<FieldValue>,
}

impl Fields<'_> {
    fn text(&self, span: Span) -> &str {
        self.source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    /// The lines of `span` when nothing but a `;` or a comment shares them.
    fn whole_lines(&self, span: Span) -> Option<RangeInclusive<usize>> {
        let before = self.source.get(..span.start as usize)?;
        let after = self.source.get(span.end as usize..)?;
        let rest = after.lines().next().unwrap_or_default().trim();
        let rest = rest.strip_prefix(';').unwrap_or(rest).trim_start();
        let alone = before
            .rsplit('\n')
            .next()
            .is_none_or(|text| text.trim().is_empty())
            && (rest.is_empty() || rest.starts_with("//"));
        let first = before.matches('\n').count() + 1;
        alone.then(|| first..=first + self.text(span).matches('\n').count())
    }

    /// The text of `value` without type syntax, comments and outer parentheses.
    fn runtime_text(&self, value: &Expression<'_>) -> String {
        let value = value.get_inner_expression();
        if let Expression::StringLiteral(text) = value {
            // `"x"` and `'x'` are one value.
            return format!("{:?}", text.value.as_str());
        }
        let mut types = TypeSyntax::default();
        types.visit_expression(value);
        let mut erased = types.spans;
        erased.extend(&self.comments);
        erased.sort_by_key(|span| (span.start, span.end));
        let whole = value.span();
        let mut text = String::new();
        let mut at = whole.start;
        for span in erased {
            if span.end <= at || span.start >= whole.end {
                continue;
            }
            text.push_str(self.text(Span::new(at, span.start.max(at))));
            at = span.end;
        }
        text.push_str(self.text(Span::new(at.min(whole.end), whole.end)));
        text.trim().to_string()
    }
}

impl<'a> Visit<'a> for Fields<'_> {
    fn visit_class(&mut self, class: &Class<'a>) {
        let name = class.id.as_ref().map_or("", |id| id.name.as_str());
        for element in &class.body.body {
            if let ClassElement::PropertyDefinition(field) = element
                && let Some(value) = &field.value
            {
                self.found.push(FieldValue {
                    class: name.to_string(),
                    key: self.text(field.key.span()).to_string(),
                    is_static: field.r#static,
                    value: self.runtime_text(value),
                    decorated: !field.decorators.is_empty(),
                    lines: self.whole_lines(field.span),
                });
            }
        }
        walk::walk_class(self, class);
    }
}

/// Spans TypeScript erases inside an expression.
#[derive(Default)]
struct TypeSyntax {
    spans: Vec<Span>,
}

impl<'a> Visit<'a> for TypeSyntax {
    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        self.spans
            .push(Span::new(it.expression.span().end, it.span.end));
        self.visit_expression(&it.expression);
    }

    fn visit_ts_satisfies_expression(&mut self, it: &TSSatisfiesExpression<'a>) {
        self.spans
            .push(Span::new(it.expression.span().end, it.span.end));
        self.visit_expression(&it.expression);
    }

    fn visit_ts_non_null_expression(&mut self, it: &TSNonNullExpression<'a>) {
        self.spans
            .push(Span::new(it.expression.span().end, it.span.end));
        self.visit_expression(&it.expression);
    }

    fn visit_ts_type_assertion(&mut self, it: &TSTypeAssertion<'a>) {
        self.spans
            .push(Span::new(it.span.start, it.expression.span().start));
        self.visit_expression(&it.expression);
    }

    fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_type_parameter_instantiation(&mut self, it: &TSTypeParameterInstantiation<'a>) {
        self.spans.push(it.span);
    }

    fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
        self.spans.push(it.span);
    }
}

#[cfg(test)]
mod tests;
