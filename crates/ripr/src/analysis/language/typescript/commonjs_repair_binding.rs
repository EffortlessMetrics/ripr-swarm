//! The CommonJS binding a repair may call by name (#20501).
//!
//! `const { discount } = require("../src/price")` gives a test the same
//! callable as `import { discount } from "../src/price.js"` when nothing can
//! put another value under that name. The two sides are proved here from
//! syntax alone, and every shape outside them refuses:
//!
//! - the owner's module writes its exports in one plain way at the top level,
//!   either `module.exports = { discount, ... }` once, or
//!   `exports.discount = discount` / `module.exports.discount = discount`
//!   lines, and uses `module`, `exports`, a top-level `this` and `arguments`
//!   nowhere else;
//! - the test file binds the name in a top-level `const` destructure of a
//!   literal relative `require`, under its own name and without a default,
//!   and never binds, writes or reads a member of `require`.
//!
//! Whether the declaration itself keeps its value, whether the module is
//! mocked and whether the name has one binding in the test file are the
//! callers' existing checks.

use super::*;
use oxc_ast::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, AssignmentTargetProperty,
    BindingIdentifier, Expression, Function, IdentifierReference, MemberExpression,
    ObjectPropertyKind, PropertyKey, PropertyKind, StaticMemberExpression, ThisExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Whether `source`, the module at `file`, exports its top-level binding
/// `name` under that same name through CommonJS, with no other export write.
pub(super) fn module_exports_binding(file: &Path, source: &str, name: &str) -> bool {
    let name = name.to_owned();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || tests_extract::file_is_opaque(source) {
            return false;
        }
        // Import and export syntax make the file an ES module, or hand
        // `module.exports` to a transpiler that writes it too.
        if parsed
            .program
            .body
            .iter()
            .any(|statement| statement.as_module_declaration().is_some())
        {
            return false;
        }
        let mut whole = 0usize;
        let mut member_writes = 0usize;
        let mut slots: Vec<(String, bool)> = Vec::new();
        for statement in &parsed.program.body {
            let Statement::ExpressionStatement(statement) = statement else {
                continue;
            };
            let Expression::AssignmentExpression(assign) = &statement.expression else {
                continue;
            };
            match export_write(assign) {
                Some(ExportWrite::Whole(entries)) => {
                    whole += 1;
                    slots.extend(entries);
                }
                Some(ExportWrite::Member(slot, same)) => {
                    member_writes += 1;
                    slots.push((slot, same));
                }
                None => {}
            }
        }
        if !matches!((whole, member_writes), (1, 0) | (0, 1..)) {
            return false;
        }
        // Each recognized write spends exactly one `module` or `exports`. Any
        // other use of either name, or of the module's `this`, may replace a
        // slot (`Object.assign(module.exports, ..)`, `const e = exports`).
        let mut uses = ModuleObjectUses::default();
        uses.visit_program(&parsed.program);
        if uses.other || uses.references != whole + member_writes {
            return false;
        }
        let mut named = slots.iter().filter(|(slot, _)| *slot == name);
        matches!((named.next(), named.next()), (Some((_, true)), None))
    })
    .unwrap_or(false)
}

enum ExportWrite {
    /// `module.exports = { .. }`: each slot, and whether it holds the binding
    /// of the same name.
    Whole(Vec<(String, bool)>),
    /// `exports.slot = value` or `module.exports.slot = value`.
    Member(String, bool),
}

fn export_write(assign: &AssignmentExpression<'_>) -> Option<ExportWrite> {
    if assign.operator != AssignmentOperator::Assign {
        return None;
    }
    let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
        return None;
    };
    if is_module_exports(target) {
        let Expression::ObjectExpression(object) = &assign.right else {
            return None;
        };
        let mut slots = Vec::new();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            if property.computed {
                return None;
            }
            let slot = match &property.key {
                PropertyKey::StaticIdentifier(key) => key.name.as_str(),
                PropertyKey::StringLiteral(key) => key.value.as_str(),
                _ => return None,
            };
            if slot == "__proto__" {
                return None;
            }
            let same = property.kind == PropertyKind::Init
                && !property.method
                && is_identifier(&property.value, slot);
            slots.push((slot.to_string(), same));
        }
        return Some(ExportWrite::Whole(slots));
    }
    let on_exports = match &target.object {
        Expression::Identifier(object) => object.name == "exports",
        Expression::StaticMemberExpression(object) => is_module_exports(object),
        _ => false,
    };
    let slot = target.property.name.as_str();
    (on_exports && slot != "__proto__")
        .then(|| ExportWrite::Member(slot.to_string(), is_identifier(&assign.right, slot)))
}

fn is_module_exports(member: &StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

fn is_identifier(expression: &Expression<'_>, name: &str) -> bool {
    matches!(expression, Expression::Identifier(identifier) if identifier.name == name)
}

/// Every way a module can name its own export object.
#[derive(Default)]
struct ModuleObjectUses {
    references: usize,
    /// A local binding of `module` or `exports`, or a use of the module
    /// function's `this` or `arguments`.
    other: bool,
    /// Enclosing functions. Methods are functions; an arrow and a class field
    /// initializer are not, so a field that reads `this` refuses the module.
    own_this: usize,
}

impl<'a> Visit<'a> for ModuleObjectUses {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        match id.name.as_str() {
            "module" | "exports" => self.references += 1,
            "arguments" if self.own_this == 0 => self.other = true,
            _ => {}
        }
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.other |= matches!(id.name.as_str(), "module" | "exports");
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.other |= self.own_this == 0;
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.own_this += 1;
        walk::walk_function(self, function, flags);
        self.own_this -= 1;
    }
}

/// Whether the test file binds `name` in a top-level
/// `const { name } = require("./relative")` that nothing in the file can
/// redirect.
pub(super) fn test_requires_binding(file: &Path, source: &str, name: &str) -> bool {
    let name = name.to_owned();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || tests_extract::file_is_opaque(source) {
            return false;
        }
        let bound = parsed.program.body.iter().any(|statement| {
            let Statement::VariableDeclaration(declaration) = statement else {
                return false;
            };
            declaration.kind.is_const()
                && declaration.declarations.iter().any(|declarator| {
                    declarator
                        .init
                        .as_ref()
                        .and_then(owners::require_string_literal_source)
                        .is_some_and(|specifier| {
                            specifier.starts_with("./") || specifier.starts_with("../")
                        })
                        && binds_own_name(&declarator.id, &name)
                })
        });
        if !bound {
            return false;
        }
        let mut uses = RequireUses::default();
        uses.visit_program(&parsed.program);
        !uses.redirected
    })
    .unwrap_or(false)
}

/// Whether the test file takes `name` out of a `require(...)` in any form: at
/// any depth, under another name, or from a computed path. It credits nothing;
/// it only names the cause of a refusal.
pub(super) fn test_mentions_required_binding(file: &Path, source: &str, name: &str) -> bool {
    let name = name.to_owned();
    parse_on_worker(file, source, move |file, source, allocator| {
        struct Taken {
            name: String,
            found: bool,
        }
        impl<'a> Visit<'a> for Taken {
            fn visit_variable_declarator(
                &mut self,
                declarator: &oxc_ast::ast::VariableDeclarator<'a>,
            ) {
                if declarator.init.as_ref().is_some_and(is_require_call)
                    && let BindingPattern::ObjectPattern(object) = &declarator.id
                {
                    self.found |= object.properties.iter().any(|property| {
                        property
                            .key
                            .static_name()
                            .is_some_and(|key| key == self.name)
                    });
                }
                walk::walk_variable_declarator(self, declarator);
            }
            fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
                if is_require_call(&assign.right)
                    && let AssignmentTarget::ObjectAssignmentTarget(object) = &assign.left
                {
                    self.found |= object.properties.iter().any(|property| match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                            property.binding.name == self.name.as_str()
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            property
                                .name
                                .static_name()
                                .is_some_and(|key| key == self.name)
                        }
                    });
                }
                walk::walk_assignment_expression(self, assign);
            }
        }
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let mut taken = Taken { name, found: false };
        taken.visit_program(&parsed.program);
        taken.found
    })
    .unwrap_or(false)
}

/// `require(...)` with any argument.
fn is_require_call(expression: &Expression<'_>) -> bool {
    matches!(expression, Expression::CallExpression(call) if is_identifier(&call.callee, "require"))
}

/// `{ name }` or `{ name: name }` among the destructured properties.
fn binds_own_name(pattern: &BindingPattern<'_>, name: &str) -> bool {
    let BindingPattern::ObjectPattern(object) = pattern else {
        return false;
    };
    object.properties.iter().any(|property| {
        !property.computed
            && matches!(&property.key, PropertyKey::StaticIdentifier(key) if key.name == name)
            && matches!(&property.value, BindingPattern::BindingIdentifier(id) if id.name == name)
    })
}

/// Anything that could make `require` answer with another module object: a
/// local `require`, a write to it, or its `cache` and other members.
#[derive(Default)]
struct RequireUses {
    redirected: bool,
}

impl<'a> Visit<'a> for RequireUses {
    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(id) if id.name == "require") {
            self.visit_arguments(&call.arguments);
        } else {
            walk::walk_call_expression(self, call);
        }
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        // `require.resolve("./x")` reads a path and replaces nothing.
        if let MemberExpression::StaticMemberExpression(access) = member
            && access.property.name == "resolve"
            && matches!(&access.object, Expression::Identifier(id) if id.name == "require")
        {
            return;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.redirected |= id.name == "require";
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.redirected |= id.name == "require";
    }
}

#[cfg(test)]
mod tests;
