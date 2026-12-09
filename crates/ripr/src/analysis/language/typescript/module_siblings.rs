//! Which top-level statements may sit beside an owner without being able to
//! change what a bounded witness reads from it (#18313).
//!
//! The loop-count and call-removal witnesses used to demand that the owner's
//! module hold nothing else. The only real concern is a sibling that can
//! rebind, shadow or mutate a name the witness relies on, so the whitelist is:
//! an import (other than a namespace import) or a function, class, variable,
//! type alias or interface declaration, optionally exported without a source
//! or specifier list, whose text never mentions a guarded name or a
//! module-scope escape hatch. Comments are not statements. Everything else
//! (expression statements, re-exports, default exports, enums, ambient
//! declarations) is refused.
//!
//! Admission is also structural, because module load runs code: a variable
//! initializer must be an inert expression (a literal, identifier, function or
//! arrow expression, or an object/array/unary/template/type-wrapped form of
//! those, with no call, `new`, assignment, update, `await`, `this`, member
//! access, spread or tagged template), a class may carry no decorator, static
//! block or non-inert field initializer or heritage, and an import must bind
//! at least one name (a side-effect-only import is refused).
use super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, BindingPattern, Class, ClassElement, ImportDeclarationSpecifier,
    ObjectPropertyKind, PropertyKey, UnaryOperator, VariableDeclaration, VariableDeclarationKind,
};

fn inert_key(key: &PropertyKey<'_>, computed: bool) -> bool {
    !computed || key.as_expression().is_some_and(inert_expression)
}

/// An expression whose evaluation at module load cannot run caller-visible
/// code: it only builds values or closures.
fn inert_expression(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::Identifier(_)
        | Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.iter().all(inert_expression),
        Expression::ParenthesizedExpression(inner) => inert_expression(&inner.expression),
        Expression::TSAsExpression(inner) => inert_expression(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => inert_expression(&inner.expression),
        Expression::TSNonNullExpression(inner) => inert_expression(&inner.expression),
        Expression::TSTypeAssertion(inner) => inert_expression(&inner.expression),
        Expression::UnaryExpression(unary) => {
            unary.operator != UnaryOperator::Delete && inert_expression(&unary.argument)
        }
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
            ArrayExpressionElement::SpreadElement(_) => false,
            ArrayExpressionElement::Elision(_) => true,
            other => other.as_expression().is_some_and(inert_expression),
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    inert_key(&property.key, property.computed) && inert_expression(&property.value)
                }
                ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        _ => false,
    }
}

fn inert_class(class: &Class<'_>) -> bool {
    class.decorators.is_empty()
        && class.super_class.as_ref().is_none_or(inert_expression)
        && class.body.body.iter().all(|element| match element {
            ClassElement::StaticBlock(_) | ClassElement::AccessorProperty(_) => false,
            ClassElement::MethodDefinition(method) => {
                method.decorators.is_empty() && inert_key(&method.key, method.computed)
            }
            ClassElement::PropertyDefinition(field) => {
                field.decorators.is_empty()
                    && inert_key(&field.key, field.computed)
                    && field.value.as_ref().is_none_or(inert_expression)
            }
            ClassElement::TSIndexSignature(_) => true,
        })
}

fn inert_variables(declaration: &VariableDeclaration<'_>) -> bool {
    matches!(
        declaration.kind,
        VariableDeclarationKind::Var
            | VariableDeclarationKind::Let
            | VariableDeclarationKind::Const
    ) && declaration.declarations.iter().all(|declarator| {
        matches!(declarator.id, BindingPattern::BindingIdentifier(_))
            && declarator.init.as_ref().is_none_or(inert_expression)
    })
}

/// Names whose presence anywhere in a sibling withholds the witness: ways to
/// reach the module's bindings or run text as code.
const ESCAPES: [&str; 4] = ["eval", "exports", "module", "require"];

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

/// Whether `name` occurs in `text` as a whole identifier-like word.
fn mentions(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    text.match_indices(name).any(|(start, _)| {
        let end = start + name.len();
        (start == 0 || !identifier_byte(bytes[start - 1]))
            && (end >= bytes.len() || !identifier_byte(bytes[end]))
    })
}

fn inert_declaration(declaration: &Declaration<'_>) -> bool {
    match declaration {
        Declaration::FunctionDeclaration(_)
        | Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSInterfaceDeclaration(_) => true,
        Declaration::ClassDeclaration(class) => inert_class(class),
        Declaration::VariableDeclaration(variables) => inert_variables(variables),
        _ => false,
    }
}

/// `statement` can sit beside the owner: it is an inert declaration or a
/// non-namespace import and neither names a guarded binding nor reaches for
/// module-scope escapes. A unicode escape could spell a guarded name, so it
/// is refused too.
pub(super) fn is_inert_sibling(statement: &Statement<'_>, source: &str, guarded: &[&str]) -> bool {
    let admitted = match statement {
        Statement::ImportDeclaration(import) => import.specifiers.as_ref().is_some_and(|specs| {
            !specs.is_empty()
                && specs.iter().all(|spec| {
                    !matches!(
                        spec,
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(_)
                    )
                })
        }),
        Statement::ExportNamedDeclaration(export) => {
            export.source.is_none()
                && export.specifiers.is_empty()
                && export.declaration.as_ref().is_some_and(inert_declaration)
        }
        _ => statement.as_declaration().is_some_and(inert_declaration),
    };
    let span = statement.span();
    let Some(text) = source.get(span.start as usize..span.end as usize) else {
        return false;
    };
    admitted
        && !text.contains("\\u")
        && !ESCAPES.iter().any(|name| mentions(text, name))
        && !guarded.iter().any(|name| mentions(text, name))
}

/// The module holds `owner_text` as exactly one exported function named
/// `name`, and every other top-level statement is an inert sibling that does
/// not mention `name`.
pub(super) fn module_holds_owner_only_among_inert_siblings(
    file: &Path,
    module: &str,
    owner_text: &str,
    name: &str,
) -> bool {
    let owner_text = owner_text.trim();
    let owner_text = owner_text
        .strip_prefix("export ")
        .unwrap_or(owner_text)
        .to_string();
    let name = name.to_string();
    super::parse::parse_on_worker(file, module, move |_, module, allocator| {
        let parsed = Parser::new(allocator, module, SourceType::ts()).parse();
        if !parsed.errors.is_empty() {
            return false;
        }
        let mut owners = 0;
        for statement in &parsed.program.body {
            if let Statement::ExportNamedDeclaration(export) = statement
                && let Some(Declaration::FunctionDeclaration(function)) = &export.declaration
                && function
                    .id
                    .as_ref()
                    .is_some_and(|id| id.name == name.as_str())
            {
                let span = function.span;
                if module.get(span.start as usize..span.end as usize) != Some(owner_text.as_str()) {
                    return false;
                }
                owners += 1;
                continue;
            }
            if !is_inert_sibling(statement, module, &[name.as_str()]) {
                return false;
            }
        }
        owners == 1
    })
    .unwrap_or(false)
}
