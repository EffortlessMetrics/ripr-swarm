//! Class methods written as arrow-function fields (`add = (n) => ...`).
//!
//! Many libraries bind their public methods this way, so that they can be
//! passed around without losing `this`. Such a field is an owner like a method
//! with a body, as long as nothing else can stand behind its name.

use super::owners::{method_field_key, owner_from_arrow};
use super::paths::SourceText;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner};
use crate::domain::OwnerKind;
use oxc_ast::ast::{
    ArrowFunctionExpression, Class, ClassElement, Declaration, ExportDefaultDeclarationKind,
    Expression, PropertyDefinition, Statement,
};
use oxc_ast_visit::Visit;
use std::path::Path;

/// The arrow functions `class` holds as instance fields, each with its owner
/// name. A field that is static, decorated, declared twice or assigned again
/// anywhere in the class is left out: a call of its name may then run another
/// function.
pub(super) fn arrow_fields<'a>(
    class: &'a Class<'a>,
) -> Vec<(
    &'a PropertyDefinition<'a>,
    &'a ArrowFunctionExpression<'a>,
    String,
)> {
    let fields: Vec<_> = class
        .body
        .body
        .iter()
        .filter_map(|element| {
            let ClassElement::PropertyDefinition(field) = element else {
                return None;
            };
            if field.r#static || field.computed || field.declare || !field.decorators.is_empty() {
                return None;
            }
            let Some(Expression::ArrowFunctionExpression(arrow)) = field.value.as_ref() else {
                return None;
            };
            Some((&**field, &**arrow, method_field_key(&field.key)?))
        })
        .collect();
    if fields.is_empty() {
        return fields;
    }
    let mut writes = MemberWrites::default();
    writes.visit_class(class);
    fields
        .into_iter()
        .filter(|(_, _, name)| {
            !writes.dynamic
                && !writes.names.contains(name)
                && class
                    .body
                    .body
                    .iter()
                    .filter(|element| element_key(element).as_ref() == Some(name))
                    .count()
                    == 1
        })
        .collect()
}

fn element_key(element: &ClassElement<'_>) -> Option<String> {
    match element {
        // An overload signature defines nothing at runtime.
        ClassElement::MethodDefinition(method) if method.value.body.is_none() => None,
        ClassElement::PropertyDefinition(field) if field.declare => None,
        _ => {
            let key = element.property_key()?;
            match key.static_name() {
                Some(name) => Some(name.to_string()),
                None => method_field_key(key),
            }
        }
    }
}

/// Every member name a class writes with `=`, on `this` or any other object.
#[derive(Default)]
struct MemberWrites {
    names: std::collections::BTreeSet<String>,
    /// A write whose member name is computed: it may be any of them.
    dynamic: bool,
}

impl<'a> Visit<'a> for MemberWrites {
    fn visit_assignment_expression(&mut self, it: &oxc_ast::ast::AssignmentExpression<'a>) {
        use oxc_ast::ast::AssignmentTarget;
        match &it.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                self.names.insert(member.property.name.to_string());
            }
            AssignmentTarget::PrivateFieldExpression(member) => {
                self.names.insert(format!("#{}", member.field.name));
            }
            // `this[name] = ...`; an element of another object is no member.
            AssignmentTarget::ComputedMemberExpression(member)
                if matches!(
                    member.object.get_inner_expression(),
                    Expression::ThisExpression(_)
                ) =>
            {
                self.dynamic = true;
            }
            _ => {}
        }
        oxc_ast_visit::walk::walk_assignment_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &oxc_ast::ast::CallExpression<'a>) {
        // `Object.assign(this, ...)` and `Object.defineProperty(this, ...)`.
        if it.arguments.first().is_some_and(|argument| {
            argument.as_expression().is_some_and(|argument| {
                matches!(
                    argument.get_inner_expression(),
                    Expression::ThisExpression(_)
                )
            })
        }) && matches!(&it.callee, Expression::StaticMemberExpression(member)
            if matches!(&member.object, Expression::Identifier(object)
                if matches!(object.name.as_str(), "Object" | "Reflect")))
        {
            self.dynamic = true;
        }
        oxc_ast_visit::walk::walk_call_expression(self, it);
    }
}

/// Whether the file is an ES module. In a CommonJS file the export write
/// decides which class a test gets, and its readers follow classes that hold
/// only methods, so an arrow field there stays unread and disclosed.
pub(super) fn is_es_module(body: &[Statement<'_>]) -> bool {
    body.iter()
        .any(|statement| statement.as_module_declaration().is_some())
}

/// The class a top-level statement declares, and whether it is the default
/// export.
fn declared_class<'a>(statement: &'a Statement<'a>) -> Option<(&'a Class<'a>, bool)> {
    match statement {
        Statement::ClassDeclaration(class) => Some((class, false)),
        Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
            Some(Declaration::ClassDeclaration(class)) => Some((class, false)),
            _ => None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::ClassDeclaration(class) => Some((class, true)),
            _ => None,
        },
        _ => None,
    }
}

/// `(class, field)` of every field that is an owner of a named class.
pub(super) fn field_names(body: &[Statement<'_>]) -> std::collections::BTreeSet<(String, String)> {
    if !is_es_module(body) {
        return Default::default();
    }
    body.iter()
        .filter_map(declared_class)
        .filter_map(|(class, _)| Some((class, class.id.as_ref()?.name.as_str())))
        .flat_map(|(class, class_name)| {
            arrow_fields(class)
                .into_iter()
                .map(move |(_, _, name)| (class_name.to_string(), name))
        })
        .collect()
}

/// Byte spans of every field that is an owner.
pub(super) fn field_spans(body: &[Statement<'_>]) -> Vec<(usize, usize)> {
    if !is_es_module(body) {
        return Vec::new();
    }
    body.iter()
        .filter_map(declared_class)
        .flat_map(|(class, _)| arrow_fields(class))
        .map(|(field, _, _)| (field.span.start as usize, field.span.end as usize))
        .collect()
}

/// One owner per arrow field of the class `statement` declares, in source
/// order.
pub(super) fn owners(
    statement: &Statement<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    let Some((class, default_export)) = declared_class(statement) else {
        return Vec::new();
    };
    arrow_fields(class)
        .into_iter()
        .map(|(field, arrow, name)| {
            let mut owner = owner_from_arrow(
                file,
                source,
                &name,
                arrow,
                field.span.start,
                !class.decorators.is_empty(),
                imports,
            );
            owner.owner_kind = OwnerKind::Method;
            owner.class_name = match &class.id {
                Some(name) => Some(name.name.to_string()),
                // As `name_anonymous_default_class` names its methods.
                None => default_export.then(|| "default".to_string()),
            };
            owner.class_default_export = default_export;
            owner
        })
        .collect()
}

#[cfg(test)]
mod tests;
