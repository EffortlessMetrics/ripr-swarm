//! A test that reads another key of a constant object (#22719).
//!
//! `export const codes = { A: 500, B: 1 }`: `expect(codes.B).toBe(1)` passes
//! whatever `A` is, so it is no evidence for a change of `A`. A read of the
//! changed key, of an object around it or of the whole constant keeps its
//! credit, and so does every read this module cannot follow.

mod own_functions;

use super::related_tests::is_javascript_identifier_char;
use super::{OwnerKind, TypeScriptOwner, is_module_exports, source_type_for};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, Class, Declaration, Expression, Function,
    IdentifierReference, ObjectExpression, ObjectPropertyKind, PropertyKey, PropertyKind,
    Statement, ThisExpression, UpdateExpression, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::path::Path;

/// Larger files are not read again for this question.
const MAX_BYTES: usize = 1 << 20;

/// `Object.prototype` members whose answer does not depend on a property's
/// value.
const PLAIN_MEMBERS: &[&str] = &[
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
];

/// One object literal on the way from the constant to the changed line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Level {
    /// The key whose value holds the changed line.
    changed: String,
    /// The other keys, when their value cannot depend on the changed one.
    others: Vec<String>,
    /// The other keys that hold a function which reads nothing from outside.
    own_functions: Vec<String>,
}

/// The keys that lead from a constant to its changed line, outermost first.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ConstantKeyPath {
    levels: Vec<Level>,
}

impl ConstantKeyPath {
    /// `None` when the owner is no top-level `const` with an object literal,
    /// or when no single key holds the changed line.
    pub(crate) fn read(
        owner: &TypeScriptOwner,
        file: &Path,
        source: &str,
        line: usize,
    ) -> Option<Self> {
        if owner.owner_kind != OwnerKind::ModuleFunction
            || owner.class_name.is_some()
            || source.len() > MAX_BYTES
        {
            return None;
        }
        let name = owner.name.clone();
        super::parse::parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            let object = constant_object(&parsed.program.body, &name)?;
            let mut start = 0usize;
            let bounds = source.split_inclusive('\n').nth(line.checked_sub(1)?)?;
            for text in source.split_inclusive('\n').take(line - 1) {
                start += text.len();
            }
            let mut levels = Vec::new();
            read_levels(
                object,
                start..start + bounds.len(),
                &name,
                &parsed.program.body,
                &mut levels,
            );
            (!levels.is_empty()).then_some(Self { levels })
        })
        .ok()
        .flatten()
    }

    /// Whether the asserted expression is nothing but a read of a key that the
    /// change leaves alone (`codes.B`, `m.codes.B.length`). `names` are the
    /// test's names for the constant. A longer expression can hold the changed
    /// key under another name.
    pub(crate) fn only_other_keys(&self, observed: &str, names: &[&str]) -> bool {
        let observed = observed.trim();
        names.iter().any(|name| {
            observed.match_indices(name).any(|(at, _)| {
                let (before, rest) = (&observed[..at], &observed[at + name.len()..]);
                let receiver = before.is_empty()
                    || before
                        .strip_suffix('.')
                        .is_some_and(|object| object.chars().all(is_javascript_identifier_char));
                receiver
                    && !rest.starts_with(is_javascript_identifier_char)
                    && (self.leaves(rest) && is_member_chain(rest) || self.calls_own_function(rest))
            })
        })
    }

    /// Whether the member reads at the start of `rest` leave the path to the
    /// changed line at a key that does not depend on it.
    fn leaves(&self, mut rest: &str) -> bool {
        for level in &self.levels {
            let Some((key, after)) = member(rest) else {
                return false;
            };
            if key != level.changed {
                return level.others.iter().any(|other| other == key)
                    || PLAIN_MEMBERS.contains(&key) && after.trim_start().starts_with('(');
            }
            rest = after;
        }
        false
    }

    /// Whether `rest` only calls another key's function that reads nothing
    /// from outside itself (`codes.add(1)`).
    fn calls_own_function(&self, mut rest: &str) -> bool {
        for level in &self.levels {
            let Some((key, after)) = member(rest) else {
                return false;
            };
            if key != level.changed {
                return level.own_functions.iter().any(|other| other == key)
                    && own_functions::is_call_with_plain_values(rest);
            }
            rest = after;
        }
        false
    }
}

/// Whether `rest` holds static member reads only, with at most the call of an
/// `Object.prototype` member at the end.
fn is_member_chain(mut rest: &str) -> bool {
    let mut last = "";
    while let Some((key, after)) = member(rest) {
        (last, rest) = (key, after);
    }
    let rest = rest.trim();
    rest.is_empty() || rest == "()" && PLAIN_MEMBERS.contains(&last)
}

/// The static key read at the start of `rest`: `.key`, `?.key`, `!.key`,
/// `['key']` or `["key"]`.
fn member(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('!').unwrap_or(rest).trim_start();
    let optional = rest.strip_prefix("?.");
    let dotted = optional.or_else(|| rest.strip_prefix('.'));
    let bracket = optional.unwrap_or(rest).trim_start();
    if let Some(inside) = bracket.strip_prefix('[') {
        let inside = inside.trim_start();
        let quote = inside
            .chars()
            .next()
            .filter(|ch| matches!(ch, '\'' | '"'))?;
        let (key, after) = inside[1..].split_once(quote)?;
        let after = after.trim_start().strip_prefix(']')?;
        return (!key.contains('\\')).then_some((key, after));
    }
    let name = dotted?.trim_start();
    let end = name
        .find(|ch| !is_javascript_identifier_char(ch))
        .unwrap_or(name.len());
    (end > 0).then(|| name.split_at(end))
}

/// The object literal of the file's one top-level `const name`, or of its
/// whole export when that has no name of its own (`export default { ... }`,
/// `module.exports = { ... }`).
pub(super) fn constant_object<'b, 'a>(
    body: &'b [Statement<'a>],
    name: &str,
) -> Option<&'b ObjectExpression<'a>> {
    if name == "default" {
        return whole_export_object(body);
    }
    let mut found = body.iter().filter_map(|statement| match statement {
        Statement::VariableDeclaration(declaration) => initializer(declaration, name),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::VariableDeclaration(declaration)) => initializer(declaration, name),
            _ => None,
        },
        _ => None,
    });
    let value = found.next()?;
    if found.next().is_some() {
        return None;
    }
    object(value)
}

fn whole_export_object<'b, 'a>(body: &'b [Statement<'a>]) -> Option<&'b ObjectExpression<'a>> {
    let mut found = body.iter().filter_map(|statement| match statement {
        Statement::ExportDefaultDeclaration(export) => export.declaration.as_expression(),
        Statement::ExpressionStatement(statement) => match &statement.expression {
            Expression::AssignmentExpression(assign) => match &assign.left {
                AssignmentTarget::StaticMemberExpression(target) if is_module_exports(target) => {
                    Some(&assign.right)
                }
                _ => None,
            },
            _ => None,
        },
        _ => None,
    });
    let value = found.next()?;
    if found.next().is_some() {
        return None;
    }
    object(value)
}

fn initializer<'b, 'a>(
    declaration: &'b VariableDeclaration<'a>,
    name: &str,
) -> Option<&'b Expression<'a>> {
    if declaration.kind != VariableDeclarationKind::Const {
        return None;
    }
    declaration
        .declarations
        .iter()
        .find(|declarator| {
            declarator
                .id
                .get_binding_identifier()
                .is_some_and(|identifier| identifier.name == name)
        })?
        .init
        .as_ref()
}

/// The literal itself, also inside parentheses, a type assertion or
/// `Object.freeze(...)`. Another call can build a value whose keys depend on
/// each other.
fn object<'b, 'a>(value: &'b Expression<'a>) -> Option<&'b ObjectExpression<'a>> {
    match value.get_inner_expression() {
        Expression::ObjectExpression(object) => Some(object),
        Expression::CallExpression(call) if call.arguments.len() == 1 => {
            let callee = call.callee.as_member_expression()?;
            let freeze = callee.static_property_name() == Some("freeze")
                && matches!(callee.object(), Expression::Identifier(object) if object.name == "Object");
            freeze
                .then(|| call.arguments.first()?.as_expression().and_then(object))
                .flatten()
        }
        _ => None,
    }
}

fn read_levels(
    literal: &ObjectExpression<'_>,
    changed: std::ops::Range<usize>,
    constant: &str,
    body: &[Statement<'_>],
    levels: &mut Vec<Level>,
) {
    let mut on_line = literal.properties.iter().filter(|property| {
        let span = property.span();
        (span.start as usize) < changed.end && (span.end as usize) > changed.start
    });
    let (Some(ObjectPropertyKind::ObjectProperty(property)), None) =
        (on_line.next(), on_line.next())
    else {
        return;
    };
    let Some(key) = static_key(&property.key).filter(|_| !property.computed) else {
        return;
    };
    let others = literal
        .properties
        .iter()
        .filter_map(|other| match other {
            ObjectPropertyKind::ObjectProperty(other)
                if !other.computed && !other.method && other.span != property.span =>
            {
                static_key(&other.key).filter(|name| {
                    *name != key && *name != "__proto__" && is_independent(&other.value, constant)
                })
            }
            _ => None,
        })
        .collect();
    // A later spread or a second spelling of the key can replace the function.
    let replaceable = literal.properties.iter().any(|other| match other {
        ObjectPropertyKind::SpreadProperty(_) => true,
        ObjectPropertyKind::ObjectProperty(other) => other.computed,
    });
    let mut own_functions: Vec<String> = Vec::new();
    for other in literal.properties.iter().filter(|_| !replaceable) {
        if let ObjectPropertyKind::ObjectProperty(other) = other
            && let Some(name) = static_key(&other.key)
        {
            own_functions.retain(|known| *known != name);
            if other.span != property.span
                && other.kind == PropertyKind::Init
                && name != "__proto__"
                && own_functions::is_own_function(&other.value, body)
            {
                own_functions.push(name);
            }
        }
    }
    levels.push(Level {
        changed: key,
        others,
        own_functions,
    });
    // A change that starts before the inner literal's first key, such as the
    // key itself, belongs to this level.
    if let Some(inner) = object(&property.value)
        && inner.properties.iter().any(|property| {
            let span = property.span();
            (span.start as usize) < changed.end && (span.end as usize) > changed.start
        })
        && (property.key.span().start as usize) < changed.start
    {
        read_levels(inner, changed, constant, body, levels);
    }
}

fn static_key(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
        PropertyKey::StringLiteral(text) => Some(text.value.to_string()),
        _ => None,
    }
}

/// Whether the value runs no function of its own, counts nothing up (`next++`)
/// and does not name the constant, so it cannot answer with the changed key's
/// value.
fn is_independent(value: &Expression<'_>, constant: &str) -> bool {
    struct Finder<'n> {
        constant: &'n str,
        found: bool,
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {
            self.found = true;
        }
        fn visit_arrow_function_expression(
            &mut self,
            _: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            self.found = true;
        }
        fn visit_class(&mut self, _: &Class<'a>) {
            self.found = true;
        }
        fn visit_this_expression(&mut self, _: &ThisExpression) {
            self.found = true;
        }
        fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
            self.found = true;
        }
        fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
            self.found = true;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            self.found |= identifier.name == self.constant;
        }
    }
    let mut finder = Finder {
        constant,
        found: false,
    };
    finder.visit_expression(value);
    !finder.found
}

#[cfg(test)]
#[path = "constant_key_guard/tests.rs"]
mod tests;
