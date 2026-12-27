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
//! block, `extends` clause or non-inert field initializer, and an import must
//! bind at least one name (a side-effect-only import is refused).
//!
//! Inert also means the load cannot throw or run user code by implicit
//! conversion (#18313 review). A template interpolation, the operand of unary
//! `+`, `-` or `~`, and a computed key coerce their value, which runs a
//! `toString`, `valueOf` or `Symbol.toPrimitive` an object may define, so
//! each must be a primitive literal form (`+` additionally refuses a BigInt,
//! which throws). An identifier read at load must already be initialized: an
//! import, a function declaration, `undefined`, `NaN`, `Infinity`, or a name an
//! earlier admitted sibling declared; anything else may throw a
//! `ReferenceError` (temporal dead zone or an undeclared global). `extends`
//! is refused because a non-constructor heritage throws at load.
use super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, BindingPattern, Class, ClassElement, ImportDeclarationSpecifier,
    ObjectPropertyKind, Program, PropertyKey, UnaryOperator, VariableDeclaration,
    VariableDeclarationKind,
};
use std::collections::BTreeSet;

/// Names a sibling may read at module load without a `ReferenceError`.
pub(super) struct LoadOrder {
    ready: BTreeSet<String>,
}

const ALWAYS_READY: [&str; 3] = ["undefined", "NaN", "Infinity"];

impl LoadOrder {
    /// The names initialized before any top-level statement runs: import
    /// bindings and (hoisted) function declarations.
    pub(super) fn new(program: &Program<'_>) -> Self {
        let mut ready: BTreeSet<String> = ALWAYS_READY
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    for spec in import.specifiers.iter().flatten() {
                        ready.insert(spec.local().name.to_string());
                    }
                }
                Statement::FunctionDeclaration(function) => {
                    ready.extend(function.id.as_ref().map(|id| id.name.to_string()));
                }
                Statement::ExportNamedDeclaration(export) => {
                    if let Some(Declaration::FunctionDeclaration(function)) = &export.declaration {
                        ready.extend(function.id.as_ref().map(|id| id.name.to_string()));
                    }
                }
                _ => {}
            }
        }
        Self { ready }
    }

    /// `statement` is an inert sibling ([`is_inert_sibling`]) given the names
    /// initialized so far; on admission its own declared names become ready.
    pub(super) fn admit(
        &mut self,
        statement: &Statement<'_>,
        source: &str,
        guarded: &[&str],
    ) -> bool {
        if !is_inert_sibling(statement, source, guarded, &self.ready) {
            return false;
        }
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            other => other.as_declaration(),
        };
        match declaration {
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                        self.ready.insert(id.name.to_string());
                    }
                }
            }
            Some(Declaration::ClassDeclaration(class)) => {
                self.ready
                    .extend(class.id.as_ref().map(|id| id.name.to_string()));
            }
            _ => {}
        }
        true
    }
}

fn inert_key(key: &PropertyKey<'_>, computed: bool) -> bool {
    !computed || key.as_expression().is_some_and(primitive_expression)
}

/// A literal primitive form: coercing it runs no user code. Identifiers are
/// excluded because their value (an object with a `toString`) is unknown.
fn primitive_expression(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::StringLiteral(_) => true,
        Expression::TemplateLiteral(template) => {
            template.expressions.iter().all(primitive_expression)
        }
        Expression::ParenthesizedExpression(inner) => primitive_expression(&inner.expression),
        Expression::TSAsExpression(inner) => primitive_expression(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => primitive_expression(&inner.expression),
        Expression::TSNonNullExpression(inner) => primitive_expression(&inner.expression),
        Expression::TSTypeAssertion(inner) => primitive_expression(&inner.expression),
        Expression::UnaryExpression(unary) => match unary.operator {
            UnaryOperator::UnaryPlus => {
                primitive_expression(&unary.argument) && !may_be_bigint(&unary.argument)
            }
            UnaryOperator::UnaryNegation
            | UnaryOperator::BitwiseNot
            | UnaryOperator::LogicalNot
            | UnaryOperator::Typeof
            | UnaryOperator::Void => primitive_expression(&unary.argument),
            UnaryOperator::Delete => false,
        },
        _ => false,
    }
}

/// Whether a primitive form may evaluate to a BigInt (`+1n` throws).
fn may_be_bigint(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::BigIntLiteral(_) => true,
        Expression::ParenthesizedExpression(inner) => may_be_bigint(&inner.expression),
        Expression::TSAsExpression(inner) => may_be_bigint(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => may_be_bigint(&inner.expression),
        Expression::TSNonNullExpression(inner) => may_be_bigint(&inner.expression),
        Expression::TSTypeAssertion(inner) => may_be_bigint(&inner.expression),
        Expression::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                UnaryOperator::UnaryNegation | UnaryOperator::BitwiseNot
            ) && may_be_bigint(&unary.argument)
        }
        _ => false,
    }
}

/// An expression whose evaluation at module load cannot run caller-visible
/// code or throw: it only builds values or closures from literals and names
/// in `ready`.
fn inert_expression(expression: &Expression<'_>, ready: &BTreeSet<String>) -> bool {
    match expression {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::FunctionExpression(_)
        | Expression::ArrowFunctionExpression(_) => true,
        Expression::Identifier(identifier) => ready.contains(identifier.name.as_str()),
        Expression::TemplateLiteral(_) => primitive_expression(expression),
        Expression::ParenthesizedExpression(inner) => inert_expression(&inner.expression, ready),
        Expression::TSAsExpression(inner) => inert_expression(&inner.expression, ready),
        Expression::TSSatisfiesExpression(inner) => inert_expression(&inner.expression, ready),
        Expression::TSNonNullExpression(inner) => inert_expression(&inner.expression, ready),
        Expression::TSTypeAssertion(inner) => inert_expression(&inner.expression, ready),
        Expression::UnaryExpression(unary) => match unary.operator {
            // These convert their operand with ToNumber/ToNumeric.
            UnaryOperator::UnaryPlus | UnaryOperator::UnaryNegation | UnaryOperator::BitwiseNot => {
                primitive_expression(expression)
            }
            UnaryOperator::LogicalNot | UnaryOperator::Typeof | UnaryOperator::Void => {
                inert_expression(&unary.argument, ready)
            }
            UnaryOperator::Delete => false,
        },
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
            ArrayExpressionElement::SpreadElement(_) => false,
            ArrayExpressionElement::Elision(_) => true,
            other => other
                .as_expression()
                .is_some_and(|element| inert_expression(element, ready)),
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    inert_key(&property.key, property.computed)
                        && inert_expression(&property.value, ready)
                }
                ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        _ => false,
    }
}

fn inert_class(class: &Class<'_>, ready: &BTreeSet<String>) -> bool {
    class.decorators.is_empty()
        && class.super_class.is_none()
        && class.body.body.iter().all(|element| match element {
            ClassElement::StaticBlock(_) | ClassElement::AccessorProperty(_) => false,
            ClassElement::MethodDefinition(method) => {
                method.decorators.is_empty() && inert_key(&method.key, method.computed)
            }
            ClassElement::PropertyDefinition(field) => {
                field.decorators.is_empty()
                    && inert_key(&field.key, field.computed)
                    && field
                        .value
                        .as_ref()
                        .is_none_or(|value| inert_expression(value, ready))
            }
            ClassElement::TSIndexSignature(_) => true,
        })
}

fn inert_variables(declaration: &VariableDeclaration<'_>, ready: &BTreeSet<String>) -> bool {
    // `let x = x` reads its own binding in its dead zone: names a declarator
    // introduces become ready only after the whole statement is admitted.
    matches!(
        declaration.kind,
        VariableDeclarationKind::Var
            | VariableDeclarationKind::Let
            | VariableDeclarationKind::Const
    ) && declaration.declarations.iter().all(|declarator| {
        matches!(declarator.id, BindingPattern::BindingIdentifier(_))
            && declarator
                .init
                .as_ref()
                .is_none_or(|init| inert_expression(init, ready))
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

fn inert_declaration(declaration: &Declaration<'_>, ready: &BTreeSet<String>) -> bool {
    match declaration {
        Declaration::FunctionDeclaration(_)
        | Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSInterfaceDeclaration(_) => true,
        Declaration::ClassDeclaration(class) => inert_class(class, ready),
        Declaration::VariableDeclaration(variables) => inert_variables(variables, ready),
        _ => false,
    }
}

/// `statement` can sit beside the owner: it is an inert declaration or a
/// non-namespace import and neither names a guarded binding nor reaches for
/// module-scope escapes. A unicode escape could spell a guarded name, so it
/// is refused too. `ready` holds the names initialized before it runs; see
/// [`LoadOrder`], the entry point.
fn is_inert_sibling(
    statement: &Statement<'_>,
    source: &str,
    guarded: &[&str],
    ready: &BTreeSet<String>,
) -> bool {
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
                && export
                    .declaration
                    .as_ref()
                    .is_some_and(|declaration| inert_declaration(declaration, ready))
        }
        _ => statement
            .as_declaration()
            .is_some_and(|declaration| inert_declaration(declaration, ready)),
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
        let mut load = LoadOrder::new(&parsed.program);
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
            if !load.admit(statement, module, &[name.as_str()]) {
                return false;
            }
        }
        owners == 1
    })
    .unwrap_or(false)
}
