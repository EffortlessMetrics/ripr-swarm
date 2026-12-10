//! Export names a module binds to a value other than the same-named
//! declaration (#17992).
//!
//! A test that imports `price` reaches the value the module exports under
//! `price`, which need not be the module's `function price`:
//!
//! ```js
//! function price(q) { return q * 3; }   // edited
//! function flat(q) { return 6; }
//! module.exports = { price: flat, raw: price };
//! // test: const { price } = require('../lib/calc'); price(2)
//! ```
//!
//! The test calls `flat`, so an edit to `function price` cannot change what
//! it observes. The relation matched the imported name against the
//! declaration name, and the export map was never consulted for a declared
//! function, so the finding read `exposed` while the test passed before and
//! after the edit.
//!
//! This module names every export slot a top-level write binds to anything
//! other than the bare same-named identifier. The owner side then stops a
//! named import or namespace member from reaching the declared function of
//! that name. Reading is fail-closed: any write of a different value (another
//! identifier, a function or arrow, a conditional, a method, a chained
//! assignment) is enough, whatever order the writes come in, because which
//! write a test observes depends on control flow this walk does not model.
//!
//! - CommonJS (no ES export statement): `module.exports = { ... }` object
//!   entries, `exports.N = v`, `module.exports.N = v` and `exports['N'] = v`.
//! - ES modules: `export { local as N }` with `local != N`, and
//!   `export { x as N } from '...'`, which binds `N` to another module's value.
//!
//! Out of scope (left as before): spread entries and computed keys in a
//! whole-export object, `Object.assign` / `Object.defineProperty` writes, and
//! writes inside functions or branches.

use oxc_ast::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, Expression, ObjectPropertyKind,
    PropertyKey, PropertyKind, Statement,
};
use std::collections::BTreeSet;

/// The export names that `statements` bind to something other than the
/// same-named top-level binding.
pub(super) fn rebound_export_names(statements: &[Statement<'_>]) -> BTreeSet<String> {
    let mut rebound = BTreeSet::new();
    let es_module = statements.iter().any(|statement| {
        matches!(
            statement,
            Statement::ExportNamedDeclaration(_)
                | Statement::ExportDefaultDeclaration(_)
                | Statement::ExportAllDeclaration(_)
        )
    });
    if es_module {
        for statement in statements {
            let Statement::ExportNamedDeclaration(export) = statement else {
                continue;
            };
            for specifier in &export.specifiers {
                let (Some(local), Some(exported)) = (
                    super::owners::module_export_name_text(&specifier.local),
                    super::owners::module_export_name_text(&specifier.exported),
                ) else {
                    continue;
                };
                if export.source.is_some() || local != exported {
                    rebound.insert(exported);
                }
            }
        }
        return rebound;
    }
    for statement in statements {
        let Statement::ExpressionStatement(expression) = statement else {
            continue;
        };
        let Expression::AssignmentExpression(assign) = &expression.expression else {
            continue;
        };
        record_assignment_chain(assign, &mut rebound);
    }
    rebound
}

/// Record every export slot written by `assign` and the assignments chained
/// on its right side (`exports.a = exports.b = value`); each target holds the
/// innermost value.
fn record_assignment_chain(assign: &AssignmentExpression<'_>, rebound: &mut BTreeSet<String>) {
    let mut targets = vec![assign];
    let mut value = &assign.right;
    while let Expression::AssignmentExpression(inner) = value.get_inner_expression() {
        targets.push(inner);
        value = &inner.right;
    }
    let value = value.get_inner_expression();
    let value_name = match value {
        Expression::Identifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    };
    for target in targets {
        if target.operator != AssignmentOperator::Assign {
            continue;
        }
        match &target.left {
            AssignmentTarget::StaticMemberExpression(member) if is_module_exports(member) => {
                if let Expression::ObjectExpression(object) = value {
                    record_object_entries(object, rebound);
                }
            }
            AssignmentTarget::StaticMemberExpression(member)
                if is_exports_object(&member.object) =>
            {
                record_slot(member.property.name.as_str(), value_name, rebound);
            }
            AssignmentTarget::ComputedMemberExpression(member)
                if is_exports_object(&member.object) =>
            {
                if let Expression::StringLiteral(key) = &member.expression {
                    record_slot(key.value.as_str(), value_name, rebound);
                }
            }
            _ => {}
        }
    }
}

/// The entries of a whole-export object literal: `{ price }` binds `price`
/// to itself, while `{ price: flat }`, `{ price: () => 6 }` and
/// `{ price() {} }` bind it to another value.
fn record_object_entries(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    rebound: &mut BTreeSet<String>,
) {
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            continue;
        };
        if property.computed {
            continue;
        }
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => continue,
        };
        let value_name = match property.value.get_inner_expression() {
            Expression::Identifier(identifier)
                if property.kind == PropertyKind::Init && !property.method =>
            {
                Some(identifier.name.as_str())
            }
            _ => None,
        };
        record_slot(key, value_name, rebound);
    }
}

fn record_slot(slot: &str, value_name: Option<&str>, rebound: &mut BTreeSet<String>) {
    if value_name != Some(slot) {
        rebound.insert(slot.to_string());
    }
}

/// `exports` or `module.exports`.
fn is_exports_object(object: &Expression<'_>) -> bool {
    match object.get_inner_expression() {
        Expression::Identifier(object) => object.name == "exports",
        Expression::StaticMemberExpression(inner) => is_module_exports(inner),
        _ => false,
    }
}

fn is_module_exports(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

#[cfg(test)]
mod tests;
