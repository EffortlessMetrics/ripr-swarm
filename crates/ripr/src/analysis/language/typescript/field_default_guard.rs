//! A changed default of a destructured field that every call passes (#23496).
//!
//! `function f({ size = 'lg', label })` uses its default only for a call that
//! leaves `size` out or passes `undefined`. When every related call passes a
//! literal value for it, the changed default never applies, and an exact
//! assertion passes on both versions. The pattern is read from the syntax
//! tree, so its lines may be broken anywhere. It stands in the parameter list,
//! or in a body that opens with `const { size = 'lg' } = options;`. The rule
//! only withdraws credit, and only on proof: a spread, a variable, a shorthand
//! or a computed key keeps the verdict.

use super::unused_default_guard::{WRAPPERS, argument_is_definitely_defined, owner_versions};
use super::*;
use oxc_ast::ast::{
    BindingPattern, FormalParameters, FunctionBody, ObjectPattern, ObjectPropertyKind,
};

/// The one destructured field whose default the edit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChangedFieldDefault {
    /// Zero-based position of the object among the owner's arguments.
    index: usize,
    pub(super) field: String,
}

impl ChangedFieldDefault {
    /// Whether a call with these arguments passes a value for the field that
    /// is not `undefined`.
    pub(super) fn filled_by(&self, arguments: &[String]) -> bool {
        // The text reader splits type arguments at their comma, which shifts
        // the positions.
        let plain = arguments.iter().take(self.index + 1).all(|argument| {
            !argument.contains(['<', '>']) && !argument.trim_start().starts_with("...")
        });
        plain
            && arguments
                .get(self.index)
                .is_some_and(|argument| object_fills(argument, &self.field))
    }
}

/// Whether `argument` is an object literal of plain keys whose `field` holds a
/// value that is not `undefined`.
fn object_fills(argument: &str, field: &str) -> bool {
    let text = format!("({argument})");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &text, SourceType::ts()).parse_expression();
    let Ok(mut expression) = parsed else {
        return false;
    };
    while let Expression::ParenthesizedExpression(inner) = expression {
        expression = inner.unbox().expression;
    }
    let Expression::ObjectExpression(object) = expression else {
        return false;
    };
    let mut filled = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return false;
        };
        let Some(key) = property.key.static_name() else {
            return false;
        };
        if property.computed || key == "__proto__" {
            return false;
        }
        if key == field {
            let span = property.value.span();
            filled = text
                .get(span.start as usize..span.end as usize)
                .map(argument_is_definitely_defined);
        }
    }
    filled == Some(true)
}

/// `Some` when the edit of the owner's 0-based line `changed` changes nothing
/// but the default value of one field the owner destructures from an argument.
pub(super) fn changed_field_default(
    file: &Path,
    owner_source: &str,
    changed: usize,
    new_line: &str,
    old_line: &str,
) -> Option<ChangedFieldDefault> {
    if !new_line.contains('=') || !old_line.contains('=') {
        return None;
    }
    let (old_source, new_source) = owner_versions(owner_source, changed, new_line, old_line)?;
    let old_fields = field_defaults(file, &old_source)?;
    let new_fields = field_defaults(file, &new_source)?;
    if old_fields.len() != new_fields.len() {
        return None;
    }
    let (old, new) = old_fields.iter().zip(&new_fields).find(|(old, new)| {
        old_source.get(old.start..old.end) != new_source.get(new.start..new.end)
    })?;
    let same_around = old_source.get(..old.start)? == new_source.get(..new.start)?
        && old_source.get(old.end..)? == new_source.get(new.end..)?;
    (same_around && old.change == new.change).then(|| new.change.clone())
}

/// One defaulted field and the byte range of its default in the source.
struct FieldDefault {
    change: ChangedFieldDefault,
    start: usize,
    end: usize,
}

/// The defaulted fields of the first function or arrow in the source.
fn field_defaults(file: &Path, source: &str) -> Option<Vec<FieldDefault>> {
    WRAPPERS.iter().find_map(|(prefix, suffix)| {
        let wrapped = format!("{prefix}{source}{suffix}");
        let offset = prefix.len();
        parse_on_worker(file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = FieldReader {
                offset,
                found: None,
            };
            oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
            reader.found
        })
        .ok()
        .flatten()
    })
}

struct FieldReader {
    offset: usize,
    found: Option<Vec<FieldDefault>>,
}

impl FieldReader {
    fn read(&mut self, params: &FormalParameters<'_>, body: Option<&FunctionBody<'_>>) {
        if self.found.is_some() {
            return;
        }
        let mut fields = Vec::new();
        for (index, item) in params.items.iter().enumerate() {
            if let BindingPattern::ObjectPattern(pattern) = &item.pattern {
                self.read_pattern(index, pattern, &mut fields);
            }
        }
        // `const { size = 'lg' } = options;` as the first statement, where the
        // parameter still holds what the call passed.
        if let Some(Statement::VariableDeclaration(declaration)) =
            body.and_then(|body| body.statements.first())
            && let [declarator] = declaration.declarations.as_slice()
            && let BindingPattern::ObjectPattern(pattern) = &declarator.id
            && let Some(Expression::Identifier(source)) = &declarator.init
            && let Some(index) = params.items.iter().position(|item| {
                matches!(&item.pattern, BindingPattern::BindingIdentifier(name)
                    if name.name == source.name)
            })
        {
            self.read_pattern(index, pattern, &mut fields);
        }
        self.found = Some(fields);
    }

    fn read_pattern(
        &self,
        index: usize,
        pattern: &ObjectPattern<'_>,
        fields: &mut Vec<FieldDefault>,
    ) {
        for property in &pattern.properties {
            let BindingPattern::AssignmentPattern(value) = &property.value else {
                continue;
            };
            let (Some(field), false) = (property.key.static_name(), property.computed) else {
                continue;
            };
            let span = value.right.span();
            let at = |position: u32| (position as usize).checked_sub(self.offset);
            if let (Some(start), Some(end)) = (at(span.start), at(span.end)) {
                fields.push(FieldDefault {
                    change: ChangedFieldDefault {
                        index,
                        field: field.to_string(),
                    },
                    start,
                    end,
                });
            }
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for FieldReader {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        match kind {
            AstKind::Function(function) => self.read(&function.params, function.body.as_deref()),
            AstKind::ArrowFunctionExpression(arrow) => self.read(&arrow.params, Some(&arrow.body)),
            _ => {}
        }
    }
}
