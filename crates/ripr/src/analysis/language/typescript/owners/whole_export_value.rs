//! A module constant that is the module's whole export (#22713): `export
//! default codes;` or `module.exports = codes;` of `const codes = { ... }`.

use super::*;
use oxc_ast::ast::VariableDeclarationKind;
use oxc_ast_visit::{Visit, walk};

/// Whether `value` is what `memo(..)` or `forwardRef(..)` of React builds. A
/// test renders it, and React runs the function handed to it (#22929). Another
/// wrapper may drop its argument.
fn is_react_component(body: &[Statement<'_>], value: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = value.get_inner_expression() else {
        return false;
    };
    let (local, imported) = match &call.callee {
        Expression::Identifier(callee) => (callee.name.as_str(), callee.name.as_str()),
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::Identifier(object) => (object.name.as_str(), member.property.name.as_str()),
            _ => return false,
        },
        _ => return false,
    };
    matches!(imported, "memo" | "forwardRef")
        && body.iter().any(|statement| {
            let Statement::ImportDeclaration(import) = statement else {
                return false;
            };
            import.source.value == "react"
                && import.specifiers.iter().flatten().any(|specifier| {
                    let named = matches!(
                        specifier,
                        ImportDeclarationSpecifier::ImportSpecifier(named)
                            if named.imported.name() == imported
                    );
                    specifier.local().name == local && named == (local == imported)
                })
        })
}

/// Whether `name` is declared by exactly one top-level `const`, exported in
/// place or not, whose value is no function ([`may_be_a_function`]) or a React
/// component ([`is_react_component`]).
pub(super) fn is_module_const(body: &[Statement<'_>], name: &str) -> bool {
    let declares = |declaration: &oxc_ast::ast::VariableDeclaration<'_>| {
        declaration.kind == VariableDeclarationKind::Const
            && !declaration.declare
            && declaration.declarations.iter().any(|declarator| {
                binding_identifier_name(&declarator.id) == Some(name)
                    && !declarator.init.as_ref().is_some_and(|value| {
                        may_be_a_function(value) && !is_react_component(body, value)
                    })
            })
    };
    body.iter()
        .filter(|statement| match statement {
            Statement::VariableDeclaration(declaration) => declares(declaration),
            Statement::ExportNamedDeclaration(export) => matches!(
                &export.declaration,
                Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration))
                    if declares(declaration)
            ),
            _ => false,
        })
        .count()
        == 1
}

/// Whether a value may be a function: written in place, chosen by an operator,
/// another binding, or built by a call that takes one. A test then calls the
/// export, and nothing says that the call runs the changed line:
/// `wrap((x) => x * 3)` may drop its argument.
fn may_be_a_function(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::ClassExpression(_)
        | Expression::Identifier(_) => true,
        Expression::CallExpression(call) => takes_a_function(&call.arguments),
        Expression::NewExpression(call) => takes_a_function(&call.arguments),
        Expression::AwaitExpression(awaited) => may_be_a_function(&awaited.argument),
        Expression::ConditionalExpression(choice) => {
            may_be_a_function(&choice.consequent) || may_be_a_function(&choice.alternate)
        }
        Expression::LogicalExpression(choice) => {
            may_be_a_function(&choice.left) || may_be_a_function(&choice.right)
        }
        Expression::SequenceExpression(sequence) => {
            sequence.expressions.last().is_some_and(may_be_a_function)
        }
        _ => false,
    }
}

/// Whether an argument holds a function or a class anywhere.
fn takes_a_function(arguments: &[oxc_ast::ast::Argument<'_>]) -> bool {
    let mut finder = FunctionFinder(false);
    for argument in arguments {
        finder.visit_argument(argument);
    }
    finder.0
}

struct FunctionFinder(bool);

impl<'a> Visit<'a> for FunctionFinder {
    fn visit_function(&mut self, _: &oxc_ast::ast::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
        self.0 = true;
    }

    fn visit_class(&mut self, _: &oxc_ast::ast::Class<'a>) {
        self.0 = true;
    }

    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if matches!(expression, Expression::ArrowFunctionExpression(_)) {
            self.0 = true;
        } else if !self.0 {
            walk::walk_expression(self, expression);
        }
    }
}

/// Marks the constant `name` as what `require()` returns. The caller has
/// checked that `module.exports = name;` is the file's one whole write.
pub(super) fn mark_commonjs_value(
    body: &[Statement<'_>],
    name: &str,
    owners: &mut [TypeScriptOwner],
) {
    if !is_module_const(body, name) {
        return;
    }
    for owner in owners.iter_mut().filter(|owner| {
        owner.class_name.is_none()
            && owner.owner_kind == OwnerKind::ModuleFunction
            && owner.name == name
    }) {
        owner.exported_as_default = true;
        owner.commonjs_default_export = true;
    }
}
