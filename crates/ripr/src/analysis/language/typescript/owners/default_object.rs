//! The plain object that supplies a default export's member bindings (rule 5).

use super::*;
use oxc_ast::ast::{
    BinaryExpression, BindingIdentifier, CallExpression, IdentifierReference, ObjectExpression,
    ObjectPropertyKind, VariableDeclarationKind,
};
use oxc_ast_visit::Visit;

/// A direct literal, a local const holding it, or the literal assigned onto a
/// local function by the intrinsic `Object.assign`. A named object or target
/// must have no other use in the module that could replace its properties.
pub(super) fn exported_literal<'a>(body: &'a [Statement<'a>]) -> Option<&'a ObjectExpression<'a>> {
    let mut defaults = body.iter().filter_map(|stmt| match stmt {
        Statement::ExportDefaultDeclaration(export) => Some(export),
        _ => None,
    });
    let export = defaults.next()?;
    if defaults.next().is_some() {
        return None;
    }
    let mut expr = export.declaration.as_expression()?.without_parentheses();
    if let Expression::Identifier(id) = expr {
        let name = id.name.as_str();
        let init = body.iter().find_map(|stmt| {
            let Statement::VariableDeclaration(decl) = stmt else {
                return None;
            };
            if decl.kind != VariableDeclarationKind::Const || decl.span.start > export.span.start {
                return None;
            }
            decl.declarations
                .iter()
                .find(|variable| binding_identifier_name(&variable.id) == Some(name))?
                .init
                .as_ref()
        })?;
        expr = init.without_parentheses();
        if !matches!(
            expr,
            Expression::ObjectExpression(_) | Expression::CallExpression(_)
        ) || !exclusive_reference(
            body,
            name,
            1,
            1,
            matches!(expr, Expression::CallExpression(_)),
            false,
        ) {
            return None;
        }
    }
    match expr {
        Expression::ObjectExpression(object) => Some(object),
        Expression::CallExpression(call) if !call.optional => {
            let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            else {
                return None;
            };
            if member.optional
                || member.property.name != "assign"
                || !member.object.is_specific_id("Object")
            {
                return None;
            }
            let [
                Argument::Identifier(target),
                Argument::ObjectExpression(object),
            ] = call.arguments.as_slice()
            else {
                return None;
            };
            // A proxy, imported callable or a previously exposed function may have
            // a setter for the property. Admit an ordinary, local declared function,
            // including one declared as `export function` (#17493): the export
            // exposes the function itself, and any other use of its name in
            // this module still counts against the exclusive references below.
            let function = body.iter().any(|stmt| match stmt {
                Statement::FunctionDeclaration(f) => {
                    f.body.is_some() && f.id.as_ref().is_some_and(|id| id.name == target.name)
                }
                Statement::ExportNamedDeclaration(export) => matches!(
                    &export.declaration,
                    Some(oxc_ast::ast::Declaration::FunctionDeclaration(f))
                        if f.body.is_some()
                            && f.id.as_ref().is_some_and(|id| id.name == target.name)
                ),
                _ => false,
            });
            // The object may also expose the target as one of its own members.
            // The test-file guard then permits that property only as a direct call.
            let properties = object
                .properties
                .iter()
                .filter_map(|property| match property {
                    ObjectPropertyKind::ObjectProperty(property) => Some(property),
                    ObjectPropertyKind::SpreadProperty(_) => None,
                });
            let target_properties = properties
                .clone()
                .filter(|p| p.value.is_specific_id(target.name.as_str()))
                .count();
            if !function
                || !exclusive_reference(
                    body,
                    target.name.as_str(),
                    1,
                    1 + target_properties,
                    true,
                    true,
                )
                || !exclusive_reference(body, "Object", 0, 1, false, false)
            {
                return None;
            }
            // A function target has non-writable or special built-in keys.
            if properties.map(|p| p.key.static_name()).any(|key| {
                matches!(
                    key.as_deref(),
                    Some("name" | "length" | "arguments" | "caller" | "prototype" | "__proto__")
                )
            }) {
                return None;
            }
            Some(object)
        }
        _ => None,
    }
}

/// The literals of the constants that the module exports under one name, each
/// with that name: `export const api = { .. }`, or `const api = { .. }` with
/// `export { api as tools }` (#22827). No other use of the constant is allowed.
pub(super) fn named_literals<'a>(
    body: &'a [Statement<'a>],
) -> Vec<(&'a str, &'a ObjectExpression<'a>)> {
    let mut literals = Vec::new();
    for stmt in body {
        let (decl, exported) = match stmt {
            Statement::VariableDeclaration(decl) => (decl, false),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(decl)) => (decl, true),
                _ => continue,
            },
            _ => continue,
        };
        if decl.kind != VariableDeclarationKind::Const {
            continue;
        }
        for variable in &decl.declarations {
            let Some(local) = binding_identifier_name(&variable.id) else {
                continue;
            };
            let Some(Expression::ObjectExpression(object)) =
                variable.init.as_ref().map(Expression::get_inner_expression)
            else {
                continue;
            };
            let mut names = exported_as(body, local);
            names.extend(exported.then_some(local));
            let [name] = names.as_slice() else {
                continue;
            };
            // The list `export { api }` reads the constant once.
            let reads = usize::from(!exported);
            if *name != "default" && used_only(body, local, 1, reads, false) {
                literals.push((*name, &**object));
            }
        }
    }
    literals
}

/// The names under which `export { .. }` lists give out `local`.
fn exported_as<'a>(body: &'a [Statement<'a>], local: &str) -> Vec<&'a str> {
    let mut names = Vec::new();
    for stmt in body {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        for specifier in export.specifiers.iter().filter(|_| export.source.is_none()) {
            if specifier
                .local
                .identifier_name()
                .is_some_and(|name| name == local)
            {
                names.push(specifier.exported.name().as_str());
            }
        }
    }
    names
}

/// Check the decoded AST identifiers. Property writes, aliases, spreads and
/// arguments all introduce another reference. A named export or direct eval
/// can expose the binding without a regular identifier use.
/// `allow_declaration_export` admits a name exported by its own function
/// declaration (`export function f`, #17493): that export exposes the
/// function, not a second binding, while a specifier or variable export of
/// the name still refuses.
fn exclusive_reference(
    body: &[Statement<'_>],
    name: &str,
    bindings: usize,
    fixed_uses: usize,
    allow_direct_calls: bool,
    allow_declaration_export: bool,
) -> bool {
    used_only(body, name, bindings, fixed_uses, allow_direct_calls)
        && (!named_exported_locals(body).contains(&name)
            || (allow_declaration_export && exported_only_by_function_declaration(body, name)))
}

/// Whether the module binds and reads `name` just so often, apart from the
/// calls that `allow_direct_calls` admits.
fn used_only(
    body: &[Statement<'_>],
    name: &str,
    bindings: usize,
    fixed_uses: usize,
    allow_direct_calls: bool,
) -> bool {
    struct Uses<'a> {
        name: &'a str,
        bindings: usize,
        references: usize,
        allowed_calls: usize,
        allow_direct_calls: bool,
        opaque: bool,
    }
    impl<'a> Visit<'a> for Uses<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let direct = self.allow_direct_calls && call.callee.is_specific_id(self.name);
            if direct || (self.name == "Object" && reads_object_intrinsic(call)) {
                self.allowed_calls += 1;
            }
            oxc_ast_visit::walk::walk_call_expression(self, call);
        }
        fn visit_binary_expression(&mut self, expression: &BinaryExpression<'a>) {
            if self.name == "Object" && expression.operator.is_equality() {
                for operand in [&expression.left, &expression.right] {
                    self.allowed_calls +=
                        usize::from(operand.is_specific_member_access("Object", "prototype"));
                }
            }
            oxc_ast_visit::walk::walk_binary_expression(self, expression);
        }
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            self.bindings += usize::from(id.name == self.name);
        }
        fn visit_ts_type(&mut self, _ty: &oxc_ast::ast::TSType<'a>) {
            // Type-only uses cannot mutate the runtime binding.
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            self.references += usize::from(id.name == self.name);
            self.opaque |= id.name == "eval";
            // The global object provides another spelling for the intrinsic.
            if self.name == "Object"
                && matches!(
                    id.name.as_str(),
                    "globalThis" | "window" | "self" | "global" | "Function"
                )
            {
                self.opaque = true;
            }
        }
    }
    // Count AST uses (including decoded identifiers), so a different use cannot
    // substitute for the known reference at the export or initializer.
    let mut uses = Uses {
        name,
        bindings: 0,
        references: 0,
        allowed_calls: 0,
        allow_direct_calls,
        opaque: false,
    };
    for stmt in body {
        uses.visit_statement(stmt);
    }
    !uses.opaque && uses.bindings == bindings && uses.references == fixed_uses + uses.allowed_calls
}

/// Whether every named export of `name` is its own function declaration
/// (`export function name`), never a specifier or a variable export.
fn exported_only_by_function_declaration(body: &[Statement<'_>], name: &str) -> bool {
    let mut exported = false;
    for stmt in body {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        match &export.declaration {
            Some(oxc_ast::ast::Declaration::FunctionDeclaration(f))
                if f.id.as_ref().is_some_and(|id| id.name == name) =>
            {
                exported = true;
            }
            Some(oxc_ast::ast::Declaration::VariableDeclaration(decl))
                if decl.declarations.iter().any(|declarator| {
                    declarator
                        .id
                        .get_binding_identifiers()
                        .iter()
                        .any(|id| id.name == name)
                }) =>
            {
                return false;
            }
            _ => {}
        }
        if export.source.is_none()
            && export.specifiers.iter().any(|specifier| {
                specifier
                    .local
                    .identifier_name()
                    .is_some_and(|id| id.as_str() == name)
            })
        {
            return false;
        }
    }
    exported
}

/// Calls on the intrinsic that inspect an object without replacing its methods.
fn reads_object_intrinsic(call: &CallExpression<'_>) -> bool {
    let Expression::StaticMemberExpression(member) = call.callee.without_parentheses() else {
        return false;
    };
    if member.object.is_specific_id("Object") {
        return matches!(
            member.property.name.as_str(),
            "hasOwn" | "getPrototypeOf" | "keys" | "values" | "entries" | "is"
        );
    }
    member.property.name == "call"
        && matches!(&member.object, Expression::StaticMemberExpression(inner) if inner.property.name == "toString" && inner.object.is_specific_member_access("Object", "prototype"))
}
