//! A module constant that is the module's whole export (#22713): `export
//! default codes;` or `module.exports = codes;` of `const codes = { ... }`.

use super::*;
use oxc_ast::ast::VariableDeclarationKind;
use oxc_ast_visit::{Visit, walk};

/// Whether `name` is declared by exactly one top-level `const`, exported in
/// place or not, whose value is no function ([`may_be_a_function`]).
pub(super) fn is_module_const(body: &[Statement<'_>], name: &str) -> bool {
    let declares = |declaration: &oxc_ast::ast::VariableDeclaration<'_>| {
        declaration.kind == VariableDeclarationKind::Const
            && !declaration.declare
            && declaration.declarations.iter().any(|declarator| {
                binding_identifier_name(&declarator.id) == Some(name)
                    && !declarator.init.as_ref().is_some_and(may_be_a_function)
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
    if !is_module_const(body, name)
        || super::super::constant_key_guard::constant_object(body, name)
            .is_some_and(|object| writes_a_key_again(body, object))
    {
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

/// An owner for a value that is not a function: the span is what the value's
/// own declaration covers.
pub(super) fn value_owner(
    name: &str,
    file: &Path,
    source: &SourceText<'_>,
    span: oxc_span::Span,
    imports: &Shared<TypeScriptImport>,
    constructor_callback: bool,
) -> TypeScriptOwner {
    TypeScriptOwner {
        name: name.to_string(),
        file: file.to_path_buf(),
        start_line: source.line_for_offset(span.start as usize),
        end_line: source.line_for_offset(span.end as usize),
        owner_kind: OwnerKind::ModuleFunction,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        imports: imports.clone(),
        method_kind: TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback,
        module_entries: Vec::new(),
        // Non-function initializers carry no resolvable signature facts:
        // no fixed positional signature the boundary witness could
        // arity-check against.
        params: Vec::new(),
        arity: None,
        source_text: None,
    }
}

/// The owner of `export default { ... }`: the object has no name of its own,
/// so it is the module's `default` (#22714).
pub(super) fn default_object(
    declaration: &ExportDefaultDeclarationKind<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
) -> Option<TypeScriptOwner> {
    let Expression::ObjectExpression(object) = declaration.as_expression()?.get_inner_expression()
    else {
        return None;
    };
    (!configures_a_tool(file) && !only_lists_names(object))
        .then(|| value_owner("default", file, source, object.span, imports, false))
}

/// The owner of the one `module.exports = { ... };` of the module. It comes
/// after the owners of the object's functions, so a line inside one of those
/// keeps the function as its owner.
pub(super) fn push_commonjs_object(
    body: &[Statement<'_>],
    file: &Path,
    source: &SourceText<'_>,
    imports: &Shared<TypeScriptImport>,
    owners: &mut Vec<TypeScriptOwner>,
) {
    let mut whole = body.iter().filter_map(|statement| {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        let Expression::AssignmentExpression(assign) = &statement.expression else {
            return None;
        };
        let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
            return None;
        };
        is_module_exports(target).then_some(assign)
    });
    let (Some(assign), None) = (whole.next(), whole.next()) else {
        return;
    };
    let Expression::ObjectExpression(object) = assign.right.get_inner_expression() else {
        return;
    };
    if assign.operator != AssignmentOperator::Assign
        || configures_a_tool(file)
        || only_lists_names(object)
        || writes_a_key_again(body, object)
    {
        return;
    }
    let mut owner = value_owner("default", file, source, object.span, imports, false);
    owner.exported_as_default = true;
    owner.commonjs_default_export = true;
    owners.push(owner);
}

/// `module.exports.A = ...` beside the object leaves open which value `A` has
/// (#4638).
fn writes_a_key_again(body: &[Statement<'_>], object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    body.iter()
        .filter_map(commonjs_named_export_property)
        .any(|name| {
            object.properties.iter().any(|property| {
                matches!(property, ObjectPropertyKind::ObjectProperty(property)
                    if property_key_name(&property.key).as_deref() == Some(name))
            })
        })
}

/// `{ add, sub }` exports what the module declares elsewhere, like
/// `export { add, sub }`.
fn only_lists_names(object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    object.properties.iter().all(|property| {
        matches!(property, ObjectPropertyKind::ObjectProperty(property) if property.shorthand)
    })
}

/// A tool's own settings file (`vite.config.ts`, `.eslintrc.js`): the tool
/// reads it, and no test imports it.
fn configures_a_tool(file: &Path) -> bool {
    let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with('.')
        || super::super::gap_reach::is_tool_config(name)
        || super::super::vitest_config_selection::is_runner_config_name(name)
        || [
            "eslint.config.",
            "prettier.config.",
            "stylelint.config.",
            "commitlint.config.",
            "lint-staged.config.",
            "tailwind.config.",
            "postcss.config.",
            "playwright.config.",
            "cypress.config.",
            "karma.conf.",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}
